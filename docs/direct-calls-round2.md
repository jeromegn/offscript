# Guarded direct calls: bounded follow-up

This follows [the first round](direct-calls.md) at `0960872e`. The original
baseline is `453d7219` (runtime code from `ea607956`). The measured implementation
is `848619ba`. There is no new JS body inliner, batch expansion, scalar calling
convention, or cross-operation speculation in this round.

**Second-round result before the follow-up below:** 1.23% fewer tiered instructions across the 13 workloads, against 0.40% in the previous round. Richards, DeltaBlue and Acorn roughly double their previous gains. The infinity-threshold control uses a dormant runtime and does **not** measure active recording cost. Landing was held because the warm page added 2.154% instructions versus the original baseline. [The startup follow-up](#warm-page-attribution-follow-up) below identifies and removes the regression.


## Recording and its cost

Production records during the last **64 heat ticks** before promotion. Heat
means function entries plus interpreted backedges, not wall-clock time. Opening
and closing the window patch the existing call instruction's opcode byte to or
from one of nine recording variants. Each recording variant updates the same
four-byte, saturating code-identity cell, clears its temporary reference, then
branches into the ordinary call handler. The handler body is shared; an early
prototype duplicated it and changed register allocation even when recording
was inactive. No call on the ordinary dispatch path checks a recording flag.

Finite-threshold heat counting checks for the two transitions. Thresholds at
most 64 start with recording enabled. Closing marks one bit in the existing
source-anchor trailer word, so subsequent background-worker polling windows
cannot reopen recording. This bounds recording by 64 heat ticks per body;
there are no per-call host crossings, allocations, or GC roots. Functions that
remain cold never execute recording opcodes.

`FERROSCRIPT_TIER_THRESHOLD=inf` selects a dormant feedback runtime: both the
recording dispatch blocks and transition checks are omitted. Such a run cannot
consume feedback. The mode is included in runtime and unit cache identities;
placement uses the same mode when selecting opcodes. The diagnostic
`FERROSCRIPT_DIRECT_CALL_FULL=1` overrides dormancy and records every interpreted
call, as the previous implementation did. `FERROSCRIPT_DIRECT_CALLS=0` remains
the A/B switch.

Memory per call site is unchanged from the first round: **4 bytes for the cell**
and **8 bytes for its positioned PC/source pair**. The latter already existed
for some callers; streamed callers gained it in the first round. A nonempty
trailer has an additional 4-byte source-anchor distance and 8 bytes for count
and magic. The window-closed marker consumes a spare bit, not another word.
There is no new reference retention. Optional diagnostics use four i64 globals (32 bytes per runtime), not per-site counters. Each used external target adds one
four-byte code-index global per caller batch. Scalar availability uses a bit in the
existing packed lazy record, without increasing its layout. Compiler-side snapshots and sets are bounded by the existing batches
and their call sites and are released with each request.

The [profile comparison](#recording-window-coverage) uses fresh deterministic
runs, with full and windowed recording until the Store-thread batch snapshot.
It compares validated, positioned JS target IDs with tier-0 records, before
scalar/PLAIN filtering; suspended callees are excluded and remain generic. A second target outside the
window can make a site look monomorphic. That loses performance on a guard
miss, never correctness. Native-only targets and invalid/non-lazy descriptor
IDs are excluded from that comparison.

## Entries outside the batch

`background::take_requests` snapshots feedback and installed scalar availability
on the Store thread. `LazyRequest.compiled_call_targets` contains only integer,
namespace-relative IDs. Source-site matching and descriptor validation remain
as in the first round; workers hold no Store GC roots.

`lazy::compact_body_installs` marks an eligible scalar table entry in the
existing packed lazy record. Once the linear-memory snapshot is complete,
draining queries `fs_lazy_scalar_code` once per distinct installed target,
on the Store thread, retaining only IDs that have a PLAIN scalar entry. No
Function or Scope is returned or rooted. This is a bounded host/Wasm crossing
at batch drain, not per JS call; query counts and thread CPU are reported
separately and included in this round's compile CPU column.

This avoids emitting a guard that would always fail: an intermediate version
did that at 23 Acorn sites. A second experiment published an availability bit
in the interpreter header at installation. That variant added 0.26% page
instructions relative to the previous round. The final implementation queries
the existing registry instead, but a similar startup delta remains; the
experiment did not establish its cause. No new interpreter-header flag or
installation-path work remains.

At unit link, `fs_lazy_scalar_code` resolves a target ID to its current code
index, verifying the packed scalar/PLAIN marks. It neither compiles a missing
callee nor retains a closure. A missing/ineligible entry returns -1. Each
successfully selected external target gets one code-index global, initialized
once when the caller unit links.

The call site tests the **Function already read before argument evaluation**.
On a match it passes that Function's own live scope, the original receiver and
arguments, using the unchanged `(scope, this, a0..a3, count, meta)` scalar ABI.
Same-batch calls remain direct Wasm calls. An external call uses
`call_indirect $fs_scalar_code_table (type $fs_scalar_signature)` **at the site**.
There is no extra adapter. Disassembly of the intermediate implementation
showed two Richards callers still calling real adapters, despite their small
size; removing those calls materially improved the result. This is call-entry
lowering, not a new JS inliner.

A mismatch takes the original call path. An old closure still carrying the
interpreter trampoline can miss once and heal through that path. Different
closures sharing compiled code use their own scopes. Replacement/recompilation
changes the live code identity and falls back. Arrow functions retain their
lexical-this frontend; constructors, wide/spread calls outside the supported
scalar sites, generators and async functions remain generic. Batch formation
and which functions become hot are unchanged. Pulling not-yet-compiled hot
callees into a batch was not implemented.

## Guard and cache

The study at `da399823:docs/operation-floors.md`, section 3 and ranked row 2,
was read without merging its branch. Its 41-instruction identity guard was a
hand-written kernel with two `eq` casts and another Function cast. Production
already used a single typed `br_on_cast_fail` and integer code identity; those
casts were absent.

The emitted production guard's successful standalone path is **32 → 29 x86
instructions**, including five entry/exit instructions: **27 → 24** without
those. Its Function type/code-identity portion remains 16 instructions. The
three removed instructions load/test the arrow marker and branch. A feedback
target's validated non-arrow code index already proves that property. Static
method guards keep the check. Realm, PLAIN and strictness/AGNOSTIC checks stay.
Caller moves and Cranelift folding vary at inlined sites; 29 is not a claim
that every site pays exactly that count. [Before](direct-calls-round2/guard-before.txt)
and [after](direct-calls-round2/guard-after.txt) are production disassemblies.

The cache includes executable/program/layout identity, namespace, options,
A/B, full/window/dormant collection and diagnostic mode. It does not key on the
transient feedback table. A cached caller retains its first guarded target
plan, but resolves external code indices again at link time. A different target
fails the live-code guard. An unavailable entry also fails safely; if that
entry becomes available later, this caller's -1 global is not refreshed.
Similarly, a permanently changed profile keeps paying misses until eviction
or cache removal. Feedback-keyed/adaptive replacement remains future work.
No Store-specific compiled code index or Function root is sent to a worker or
persisted as an unchecked assumption.

## Method

Release CLIs were built only with `scripts/agent-cargo.sh rustc --release
--locked --offline --features test262-cache --bin ferroscript`, under a 24 GiB
scope and timeout, with the worktree's target. The original and previous
binaries are the SHA-identified release artifacts used in the first report.
The raw evidence records all three hashes.

Each benchmark process ran in an 8 GiB, zero-swap systemd scope with a 240 s
timeout, pinned to CPU 15. Runs used `perf stat` user-mode instructions and
cycles, deterministic tier-up, and a 1000 ms end-of-run tier settle. Cache
leaves are private mode-0700 directories per workload/binary/configuration.
The first visit was discarded; another unmeasured visit settled cache replay.
The 13 workloads use paired `NAME.n.js - NAME.0.js` counts. Seven repetitions
rotate the three binaries and alternate N/0 order. Native controls and
interpreter-only comparisons use three repetitions. Page uses nine whole
warm-process repetitions with default threshold, without N/0 subtraction.

Counts/profile diagnostics run separately from performance measurements.
Compilation uses three runs with warm runtime caches and removed tier records;
frontend, native and the added Store-query **thread CPU** are summed, and native `.text`/Wasm sizes are
recorded. The diagnostics in those runs are identical between configurations;
per-call guard counters are disabled. Minima, medians, samples, exit codes,
load averages and checksums are in [results.json](direct-calls-round2/results.json).
Reproduce with [measure.py](direct-calls-round2/measure.py), setting `DIRECT_ROOT`
to an output directory containing the four binary names documented by the
script, and [summarise.py](direct-calls-round2/summarise.py) with that directory
as its argument. The host was shared and busy; no time was spent waiting for quiet. Small cycle
changes are less reliable than the instruction counts, as the native control
also demonstrates.

## Tiered measurements

B → P → A means original baseline, previous round, this round. Counts are billions; positive saved percentages are improvements. These rerun P alongside A, rather than comparing cycle counts from different measurement sessions.

| Workload | Instructions B → P → A | P saved % | A saved % | Cycles B → P → A | Study direct % |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 9.4608 → 9.4596 → 9.4383 | +0.014 | +0.238 | 2.3404 → 2.3218 → 2.3306 | 1.30 |
| app-classes | 9.5378 → 9.4886 → 9.4511 | +0.516 | +0.908 | 2.5607 → 2.5422 → 2.5683 | 1.76 |
| app-functional | 14.1175 → 14.1261 → 14.0707 | -0.061 | +0.331 | 3.6927 → 4.0861 → 3.7567 | 0.82 |
| app-json | 14.7583 → 14.7592 → 14.7588 | -0.006 | -0.004 | 3.7921 → 3.8113 → 3.8591 | 0.54 |
| app-text | 7.8038 → 7.8190 → 7.7711 | -0.196 | +0.419 | 2.2493 → 2.3532 → 2.4528 | 0.85 |
| app-vdom | 8.1334 → 8.1346 → 8.1296 | -0.014 | +0.047 | 2.7596 → 2.6070 → 2.5953 | 3.19 |
| app-mapset | 8.3983 → 8.4197 → 8.4061 | -0.254 | -0.092 | 2.7275 → 2.6808 → 2.8369 | 0.51 |
| tooling-acorn | 11.5386 → 11.4282 → 11.3027 | +0.956 | +2.044 | 4.2120 → 4.1061 → 4.0848 | 3.67 |
| tooling-prettier | 14.8374 → 14.8680 → 14.7683 | -0.206 | +0.466 | 5.8648 → 6.1305 → 5.7098 | 2.44 |
| zoo-richards | 7.4092 → 7.2590 → 7.1180 | +2.027 | +3.930 | 2.0355 → 2.0120 → 1.9551 | 8.65 |
| zoo-raytrace | 7.1685 → 7.1487 → 7.1231 | +0.276 | +0.634 | 2.2549 → 2.2649 → 2.2331 | 1.97 |
| zoo-deltablue | 9.9174 → 9.6408 → 9.1295 | +2.789 | +7.945 | 2.5987 → 2.4423 → 2.2677 | 11.63 |
| zoo-navier-stokes | 8.5211 → 8.5271 → 8.5219 | -0.071 | -0.010 | 1.8863 → 1.9900 → 1.9983 | 0.00 |

Tiered `uptime` start: `14:30:32  up 21 days  6:53,  0 users,  load average: 9.64, 13.21, 14.31`; end: `14:38:09  up 21 days  7:00,  0 users,  load average: 24.34, 21.17, 17.56`.

### Warm page

| Binary | Min instructions | Median instructions | Min cycles | Median cycles |
| --- | ---: | ---: | ---: | ---: |
| baseline | 138,627,936 | 138,641,475 | 63,646,388 | 71,413,348 |
| previous | 141,213,075 | 141,237,547 | 60,756,117 | 67,707,039 |
| after | 141,592,008 | 141,627,146 | 60,502,602 | 68,996,175 |

Added instructions versus B: P +1.873%, A +2.154%. A versus P: +0.276%. No tier-up sites execute on this page.

## Call coverage

Sites count additional feedback guards. Hits/misses are executed full-N guard outcomes, including startup, from separate diagnostic runs. Mono/outside/ready counts are fresh Store-thread snapshots. Generic counts exclude existing static direct guards.

| Workload | Sites P → A | External A | Hits A | Misses A | Mono / outside / outside ready | Approx. generic A |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-objects | 9 → 10 | 2 | 591,111 | 0 | 15 / 2 / 2 | ~0 |
| app-classes | 6 → 16 | 10 | 1,469,796 | 6 | 31 / 19 / 10 | ~14 |
| app-functional | 0 → 10 | 10 | 1,482,526 | 0 | 30 / 17 / 10 | ~20 |
| app-json | 1 → 31 | 30 | 55,220 | 0 | 36 / 31 / 30 | ~1 |
| app-text | 14 → 9 | 1 | 1,079,560 | 0 | 9 / 1 / 1 | ~0 |
| app-vdom | 4 → 14 | 10 | 116,213 | 5,580 | 47 / 28 / 10 | ~20 |
| app-mapset | 1 → 1 | 0 | 2,000 | 0 | 6 / 0 / 0 | ~3 |
| tooling-acorn | 40 → 220 | 179 | 5,346,660 | 14,312 | 332 / 277 / 179 | ~106 |
| tooling-prettier | 54 → 268 | 220 | 2,568,477 | 53,045 | 611 / 478 / 222 | ~295 |
| zoo-richards | 15 → 18 | 4 | 9,416,702 | 8 | 20 / 6 / 4 | ~2 |
| zoo-raytrace | 14 → 48 | 36 | 1,966,629 | 2 | 74 / 62 / 36 | ~26 |
| zoo-deltablue | 17 → 70 | 56 | 20,018,608 | 432,791 | 83 / 69 / 56 | ~13 |
| zoo-navier-stokes | 0 → 0 | 0 | 0 | 0 | 0 / 0 / 0 | ~0 |

The Store filtering columns below count bytecode sites; compiler rejection and guard columns count lowered placements. Lowering can coalesce or duplicate source positions, so this is not an additive partition and the remaining-generic column above is approximate. “Body proof” means no same-batch scalar/PLAIN body; “site” includes constructor, spread/wide lowering and unmatched markers. “Other” is a residual including rejected source headers. “Unavailable at link” is a guarded entry that could not be resolved on cache replay, reported separately.

| Workload | Outside uncompiled | Outside no scalar/PLAIN | Arrow | Body proof | Site | Operands/protocol | Other | Existing static | Unavailable at link |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-objects | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 5 | 0 |
| app-classes | 1 | 8 | 0 | 3 | 0 | 2 | 0 | 1 | 0 |
| app-functional | 0 | 3 | 16 | 1 | 0 | 0 | 0 | 0 | 0 |
| app-json | 1 | 0 | 0 | 0 | 0 | 0 | 0 | 4 | 0 |
| app-text | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| app-vdom | 5 | 13 | 0 | 0 | 0 | 2 | 0 | 13 | 0 |
| app-mapset | 0 | 0 | 3 | 0 | 0 | 0 | 0 | 2 | 0 |
| tooling-acorn | 73 | 25 | 0 | 8 | 0 | 0 | 0 | 6 | 0 |
| tooling-prettier | 131 | 34 | 103 | 24 | 3 | 0 | 0 | 48 | 0 |
| zoo-richards | 2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| zoo-raytrace | 8 | 18 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| zoo-deltablue | 13 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| zoo-navier-stokes | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |

## Plain-native control

| Workload | Instructions B → P → A | P saved % | A saved % | Cycles B → P → A |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 9.2045 → 9.2045 → 9.2045 | +0.000 | -0.000 | 2.2669 → 2.2116 → 2.2049 |
| app-classes | 9.2433 → 9.2414 → 9.2433 | +0.021 | -0.000 | 2.4793 → 2.4949 → 2.4663 |
| app-functional | 11.3108 → 11.3108 → 11.3108 | +0.000 | +0.000 | 3.0193 → 3.0854 → 3.0845 |
| app-json | 15.3316 → 15.3316 → 15.3316 | +0.000 | -0.000 | 3.7782 → 3.7337 → 3.8202 |
| app-text | 7.2945 → 7.2945 → 7.2945 | +0.000 | -0.000 | 1.9088 → 1.9361 → 1.9104 |
| app-vdom | 7.6569 → 7.6569 → 7.6569 | -0.000 | -0.000 | 1.9455 → 2.0216 → 1.9525 |
| app-mapset | 7.6239 → 7.6214 → 7.6239 | +0.033 | +0.000 | 1.9557 → 1.9483 → 1.9343 |
| tooling-acorn | 8.8206 → 8.8206 → 8.8206 | -0.000 | +0.000 | 2.9792 → 3.1554 → 2.9343 |
| tooling-prettier | 12.3933 → 12.3932 → 12.3933 | +0.001 | +0.000 | 4.0127 → 4.0045 → 3.9962 |
| zoo-richards | 6.8219 → 6.8219 → 6.8219 | +0.000 | -0.000 | 1.7222 → 1.7521 → 1.7344 |
| zoo-raytrace | 6.7722 → 6.7707 → 6.7722 | +0.022 | +0.000 | 1.9203 → 1.9049 → 1.9103 |
| zoo-deltablue | 9.1242 → 9.1242 → 9.1242 | +0.000 | -0.000 | 2.2710 → 2.2367 → 2.2414 |
| zoo-navier-stokes | 7.5579 → 7.5578 → 7.5579 | +0.000 | -0.000 | 1.7153 → 1.5495 → 1.5322 |

Native `uptime` start: `14:40:37  up 21 days  7:03,  0 users,  load average: 8.14, 16.04, 16.21`; end: `14:45:51  up 21 days  7:08,  0 users,  load average: 2.99, 8.08, 12.71`.

## Dormant infinity-threshold control

Threshold is infinity. These A runs omit recording and its transition checks; their near-zero difference is **not feedback collection cost**. P still records on every interpreted call. Dynamic workload counts subtract the paired baseline, as in the first round; the default-threshold page is the relevant startup measurement.

| Workload | Instructions B → P → A | P added % | A added % | A off/on added % |
| --- | ---: | ---: | ---: | ---: |
| zoo-richards | 26.5107 → 27.0227 → 26.5107 | +1.931 | +0.000 | +0.000 |
| app-objects | 19.0616 → 19.3104 → 19.0625 | +1.305 | +0.005 | +0.000 |
| tooling-acorn | 29.2241 → 29.8816 → 29.2183 | +2.250 | -0.020 | +0.000 |

Feedback `uptime` start: `14:38:10  up 21 days  7:00,  0 users,  load average: 24.34, 21.17, 17.56`; end: `14:40:36  up 21 days  7:03,  0 users,  load average: 8.14, 16.04, 16.21`.

## Recording-window coverage

“Retained” means the same validated target as full recording. “False mono” means full recording saturated to polymorphic/opaque but the window selected one eligible target. It is a site-count comparison, not execution-weighted. Cells sharing a function/source position are grouped, matching the compiler’s current site key.

| Workload | Full mono | Window mono | Retained | Retained/full | False mono | False/window |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-objects | 32 | 15 | 15 | 46.9% | 0 | 0.00% |
| app-classes | 43 | 31 | 31 | 72.1% | 0 | 0.00% |
| app-functional | 59 | 29 | 29 | 49.2% | 0 | 0.00% |
| app-json | 36 | 36 | 36 | 100.0% | 0 | 0.00% |
| app-text | 23 | 9 | 9 | 39.1% | 0 | 0.00% |
| app-vdom | 52 | 47 | 47 | 90.4% | 0 | 0.00% |
| app-mapset | 25 | 6 | 6 | 24.0% | 0 | 0.00% |
| tooling-acorn | 368 | 332 | 331 | 89.9% | 1 | 0.30% |
| tooling-prettier | 715 | 610 | 605 | 84.6% | 5 | 0.82% |
| zoo-richards | 21 | 20 | 20 | 95.2% | 0 | 0.00% |
| zoo-raytrace | 79 | 74 | 74 | 93.7% | 0 | 0.00% |
| zoo-deltablue | 103 | 83 | 79 | 76.7% | 4 | 4.82% |
| zoo-navier-stokes | 12 | 0 | 0 | 0.0% | 0 | — |
| Total | 1568 | 1292 | 1282 | 81.8% | 10 | 0.77% |

Remaining kinds, counted as recorded sites (columns can overlap):

| Workload | Arrow | Suspended | new/super | Spread |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 0 | 0 | 0 | 0 |
| app-classes | 0 | 0 | 0 | 0 |
| app-functional | 16 | 0 | 0 | 2 |
| app-json | 0 | 0 | 1 | 0 |
| app-text | 0 | 0 | 0 | 0 |
| app-vdom | 0 | 0 | 1 | 0 |
| app-mapset | 3 | 0 | 0 | 0 |
| tooling-acorn | 0 | 0 | 11 | 0 |
| tooling-prettier | 103 | 2 | 0 | 4 |
| zoo-richards | 0 | 0 | 0 | 0 |
| zoo-raytrace | 0 | 0 | 18 | 0 |
| zoo-deltablue | 0 | 0 | 10 | 0 |
| zoo-navier-stokes | 0 | 0 | 0 | 0 |

These counters do not measure executed generic-kind frequency. Arrows are a visible gap in functional code; construction/spread and suspended sites are less prevalent by site count. No additional kind was specialised in this bounded round. Literal wide calls share ordinary opcodes and appear in the site-rejection column above.

## Tier-up code and compile CPU

Text is page-rounded `Module::text()`, excluding fixed runtime code. Compile time sums frontend/native thread CPU plus the added Store-query CPU, not elapsed workload time.

| Workload | Text KiB B → P → A | Growth % P / A | CPU ms B → P → A | CPU change % P / A |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 152 → 160 → 160 | +5.26 / +5.26 | 90.31 → 93.24 → 92.57 | +3.24 / +2.49 |
| app-classes | 280 → 288 → 292 | +2.86 / +4.29 | 158.76 → 161.86 → 158.72 | +1.95 / -0.02 |
| app-functional | 364 → 364 → 368 | +0.00 / +1.10 | 198.07 → 199.48 → 191.46 | +0.71 / -3.34 |
| app-json | 128 → 128 → 132 | +0.00 / +3.12 | 79.27 → 79.35 → 82.37 | +0.10 / +3.92 |
| app-text | 128 → 128 → 128 | +0.00 / +0.00 | 76.96 → 77.32 → 76.39 | +0.48 / -0.73 |
| app-vdom | 260 → 260 → 264 | +0.00 / +1.54 | 141.87 → 145.87 → 143.19 | +2.82 / +0.93 |
| app-mapset | 216 → 216 → 216 | +0.00 / +0.00 | 122.20 → 124.42 → 120.17 | +1.82 / -1.66 |
| tooling-acorn | 732 → 744 → 796 | +1.64 / +8.74 | 369.61 → 376.90 → 395.55 | +1.97 / +7.02 |
| tooling-prettier | 2048 → 2060 → 2128 | +0.59 / +3.91 | 1037.46 → 1070.92 → 1043.47 | +3.23 / +0.58 |
| zoo-richards | 84 → 88 → 92 | +4.76 / +9.52 | 52.42 → 53.05 → 53.26 | +1.19 / +1.59 |
| zoo-raytrace | 196 → 196 → 212 | +0.00 / +8.16 | 124.57 → 124.63 → 128.07 | +0.05 / +2.81 |
| zoo-deltablue | 212 → 216 → 236 | +1.89 / +11.32 | 119.90 → 123.30 → 130.83 | +2.84 / +9.12 |
| zoo-navier-stokes | 84 → 84 → 84 | +0.00 / +0.00 | 50.20 → 50.25 → 49.49 | +0.10 / -1.41 |

Compile `uptime` start: `14:45:52  up 21 days  7:08,  0 users,  load average: 2.99, 8.08, 12.71`; end: `14:50:41  up 21 days  7:13,  0 users,  load average: 3.53, 5.17, 10.19`.


## Changed paths

`src/tier0{,/runtime,/deferred}.rs` add the recording opcode variants,
window transitions and placement. `call_feedback::{collecting,snapshot}`
select the collection mode and validate immutable source-site/target IDs.
`background::take_requests` snapshots and filters installed entries;
`LazyRequest.compiled_call_targets` transports the non-rooting IDs.
`lazy::{compact_body_installs,install}` publishes the scalar-entry bit and
provides the non-compiling lookup. `units::compile_lazy_unit` resolves targets,
and `call_protocol::direct_calls` emits same-batch direct calls or the external
typed table call. Tier-up/native cache identities include the new modes.

## Checks and limits

- `scripts/agent-cargo.sh test --test js_regressions`, default and unoptimized: **1,508 passed, 0 failed** ([log](direct-calls-round2/js-regressions.log.gz)).
- Extended `direct-call-feedback.js`: native, interpreter-only, deterministic threshold 2 and A/B off all match Node; threshold 1000 and threshold 2 also pass cold and cached ([modes](direct-calls-round2/regression-driver.log.gz), [cache/default threshold](direct-calls-round2/diag-regression-driver.log.gz)).
- Additional `tier_boundaries_execute_and_tier_up` unit check: **passed**, covering both optimization configurations and thresholds 0, infinity and 2 ([log](direct-calls-round2/tier-boundaries.log.gz)). It found and verified the fix for flattened empty recording aliases in the legacy EH text adapter.
- Workload exits and deterministic digests: **all matched**. Per-run records and diagnostics are included.
- `python3 scripts/agents.py check --path .`: **passed** ([record](direct-calls-round2/agents-check.json)).


The regression adds earlier-batch publication, a target changed after the
recording window closes, a fresh closure of published code with a different
scope, replacement followed by collection and tier-up, and previously compiled
default/rest/aliased-arguments targets. Expected stdout comes from Node
24.16.0 at the requested Nix path. Existing cases still cover evaluation order,
getters, bound/arrow functions, construction/new.target, call/apply, exceptions,
exact normalized stack positions, call budget and suspended callees.

No Test262, merge to another branch, or push was performed. The requested
origin/main fetch/merge was performed in this worktree. The full landing checks
were intentionally deferred as requested. The additional tier-boundary unit
check covers both optimized and unoptimized runtime configurations; the CLI
has no `--unoptimized` flag. No batch expansion or arrow,
constructor, wide-argument, generator or async fast path was added.

## Second-round judgement before startup attribution

The window retains 1,282/1,568 (81.8%) of full-recording single-target source sites correctly. 10/1,292 (0.77%) window-monomorphic sites were polymorphic/opaque in the full reference. These are conservative performance assumptions protected by the live guard, not unchecked type facts.

The common runtime's native text grows by 8,192 bytes (0.10%). The selected common entry shell remains 4,096 bytes. Variable tier-up text grows at most 11.32%; including the common runtime, the largest combined text growth is 0.88%. Maximum median compile CPU growth, including the added query CPU, is 9.12%. The largest median Store-query cost is 0.090 ms (226 queries, tooling-prettier). No query failed. Guard counters and query diagnostics are excluded from performance runs except for the required query work itself.

This is worth retaining as the direct-call implementation: the native control is unchanged in instructions, the infinity-threshold control is dormant, and the three limiting workloads roughly double their gains without a scalar ABI change or body inliner. The original direct-call estimate remains an upper bound: outside calls still pay an indirect entry, boxing and call-budget costs; cold/uncompiled callees and unsupported call forms remain generic, and existing static paths had already removed some work.

I would **not land yet under the stated no-page-regression target**. The steady-state instruction trade is positive, but the measured startup delta needs to be explained and removed or explicitly accepted. I did not expand batches, add another callee kind, or start inlining to pursue a larger headline. The remaining work is startup attribution and the full landing checks, not a scalar calling-convention redesign.



## Warm-page attribution follow-up

The page budget is now met. A contained change in `tier0::linked::Data::plan`
decodes compact relocation runs directly rather than routing them through the
per-word `Records` iterator. It preserves the wire format, validation, retained
run vector and relocation application. Call feedback, its recording window,
cache identities, guards and call coverage are unchanged. No JS body inlining was added.
The production change is commit `742d0bc0`; `78bdd4d0` extends its relocation
order oracle. The [results and binary hashes](direct-calls-round2/page-attribution/results.json),
[raw runs](direct-calls-round2/page-attribution/raw-runs.json.gz),
[phase and check evidence](direct-calls-round2/page-attribution/evidence.log.gz),
and [symbol comparison](direct-calls-round2/page-attribution/symbols.csv)
are retained beside this note.

### Where the extra instructions went

A `perf stat -e instructions:u --per-thread -t TIDS` attachment, made before
the guest thread entered its body, counted 136.817M guest instructions in
baseline, 139.805M before the fix, and 135.238M after. The main thread retired
only 0.006M after attachment and jemalloc's background thread 0.001M; there was
no tier-up compiler thread on this warm page. Attachment excludes early CLI
initialization, so these are attribution counts, not the whole-process totals.

An opt-in diagnostic interposer opens a non-inheriting user-instruction counter
on each thread and reads it at the existing load-timing marks. Matched diagnostic
rebuilds add the [same three boundary marks](direct-calls-round2/page-attribution/phase-marks.patch)
to both sources. A second [matched patch](direct-calls-round2/page-attribution/link-marks.patch)
separates binding from relocation planning. Diagnostic I/O is excluded from the
primary benchmark runs. Rounded instruction counts for one matched phase pair:

| Phase | Baseline M | Round 2 M | Added M |
| --- | ---: | ---: | ---: |
| Engine setup | 1.336 | 1.335 | -0.002 |
| Source identity/cache lookup, native record and descriptor load | 20.134 | 20.154 | +0.021 |
| Runtime native load | 12.889 | 12.891 | +0.002 |
| Instantiation | 3.082 | 3.076 | -0.006 |
| Page-start bootstrap | 3.814 | 3.814 | 0.000 |
| Script link | 14.018 | 16.763 | **+2.745** |
| Script execution, including restored deferred bytecode placement | 76.390 | 76.542 | +0.152 |
| Store release and command teardown | 5.211 | 5.247 | +0.037 |

About **2.335M** of the link delta is `Data::plan`, **0.395M** is the
preceding descriptor/free-binding mapping (`Program::bind`), and about **0.016M**
is the remaining link work. Execution adds about **0.152M**, with roughly
**0.05M** elsewhere. This accounts for the approximately **2.95M** whole-process
difference in the new runs. No batch-drain snapshot, registry query, native tier-up
compile or executed speculative guard accounts for it.

This is a **release code-generation regression in unchanged loader code**.
Baseline and round 2 process 110,332 and 110,338 compact relocation runs,
respectively, containing exactly the same 178,608 relocation words. The input
growth therefore cannot explain 2.335M more instructions: it averages about
21 additional instructions per run. The release disassemblies show different
handling of the nested iterator/result state. Baseline's `Data::plan` is 2,220
bytes; both round 1 and round 2 versions are 2,021 bytes, despite the higher
executed instruction count ([baseline](direct-calls-round2/page-attribution/plan-base-full.asm),
[round 1](direct-calls-round2/page-attribution/plan-previous-full.asm),
[round 2](direct-calls-round2/page-attribution/plan-after-full.asm)). Round 1's
binding-plus-plan interval already adds about 2.33M; round 2 adds another
0.39M there. This explains why narrowing the recording window did not remove
the page regression.

The compact planner now follows the existing compact validator: decode one
token, check the first and last addresses of its run, and append it only when
its words can change. It avoids constructing the per-word iterator's state and
rechecking its endpoint arithmetic. The fixed production binding/plan/placement
interval drops from 12.401M to 7.816M instructions. This removes the regression
and some pre-existing loader work; it does **not** establish that feedback is
free. The approximately 0.39M binding code-generation difference remains outside
the changed planner; this follow-up stops within the page budget rather than changing that path too. No extra allocation or retained representation is added;
the same bounded run vector is released after linking. The cached image still
contains the feedback cells and source-site trailers.

The required `perf record -e instructions:u -c 20011` profiles were collected
without `-F`. The host limits sampling to 3,000/s and throttled these short
runs (95/96 samples); their symbol counts are qualitative. Supplementary
4,000,003-period profiles over 300 warm processes also identify relocation
planning, but still have throttling. They are not used to infer instruction
shares: exact phase counters provide the attribution. No host sampling limit
was changed. Cached ELF symbols name the Wasm code without enabling perf-map
registration in the supplementary or final mandatory profiles.

### Switch and cache checks

Three warm whole-process repetitions per configuration, separate 0700 caches.
The following is the **unfixed round-2 binary**, to identify causes; reductions
are relative to its default-threshold count. Changing threshold changes ordinary
heat counting as well as recording, so infinity is not a recording-cost control.

| Configuration | Median instructions M | Removes from default M |
| --- | ---: | ---: |
| Default window, threshold 1000 | 141.565 | +0.000 |
| DIRECT_CALLS=0, threshold 1000 | 141.382 | +0.184 |
| Full recording, threshold 1000 | 141.575 | -0.009 |
| Dormant, threshold infinity | 140.678 | +0.887 |
| Window, threshold 1,000,000 | 140.834 | +0.732 |

The baseline itself saves 0.750M at infinity (138.596M to 137.846M).
Every current-binary switch retains the expensive link interval. With the
**fixed** binary, a separate three-run off/on check gives 136.850M / 137.037M:
about **0.187M (0.137%)** for the active finite-threshold runtime paths on this
page. Cells and source metadata exist in both, so this is not their total cost.

Both original binaries have **13 cache files**, and a traced warm run makes
exactly the same **eight successful cached artifact opens**, with no misses,
replacement writes, or new compilation: entry shell, deferred-body record,
unit Wasm, lazy-link record, full tier-0 entry, main runtime, regexp and Intl.
Cache contents total 23,633,751 bytes in baseline and 23,715,636 in round 2
(+81,885 bytes). The mapped script image grows by 69,632 bytes; the deferred
body file by 1,271 bytes. Cache lookup/source hashing and native deserialization
have nearly equal phase counts. Neither a stale cache identity nor parsing on
later visits explains the increase.

### Warm results and memory

Nine whole-process page repetitions, cyclically alternating baseline / round 2 /
fix, after discarding the cold visit and the next settling visit. Each binary
has its own 0700 cache. Default threshold, deterministic tiering, 1,000 ms
settling, CPU 14, user instructions/cycles; each run is in an 8 GiB, zero-swap
scope with a 240 s timeout. Instructions and cycles below are **minimum / median**.
The baseline here is the same `453d7219` binary as before.

| Page binary | Instructions M | Change vs baseline | Cycles M |
| --- | ---: | ---: | ---: |
| 453d7219 | 138.6023 / 138.6188 | +0.000% | 58.721 / 62.107 |
| ab6d30d2 | 141.5718 / 141.5928 | +2.145% | 59.636 / 62.081 |
| Fixed | 137.0118 / 137.0289 | -1.147% | 58.467 / 59.490 |

Separate nine-run alternating memory/fault measurements use the same warm caches.
`RssAnon` is sampled from the actual CLI process every 200 us (observed maximum
sampling gap 0.70 ms); these are sampled peaks, not an exact kernel anonymous-RSS
high-water counter. The sampler runs on CPU 15, and is absent from instruction
measurements. The tiny PID-reporting preload is common to all memory runs. Faults are perf’s user minor/major-fault events; two runs have three major faults despite hitting the engine caches.

| Page binary | Median minor faults | Median major faults (maximum) | Median sampled peak RssAnon KiB (range) |
| --- | ---: | ---: | ---: |
| 453d7219 | 4,065 | 0 (0) | 17,596 (17,540–17,612) |
| ab6d30d2 | 4,103 | 0 (3) | 17,612 (17,560–17,636) |
| Fixed | 4,078 | 0 (3) | 17,608 (17,524–17,636) |

The median anonymous peak is 12 KiB above baseline and 4 KiB below round 2,
within the observed spread. Transient sampled lower peaks should not be read as a memory saving.
The slightly larger cached image and additional host-code page faults remain.

Seven warm paired N-minus-0 repetitions on the three requested tiered workloads,
with the same alternation and scope rules. Values are minimum / median millions;
gains use the median instruction count against baseline. The loader change does
not alter the dynamic instruction gains.

| Workload | Instructions M: baseline / round 2 / fixed | Gain: round 2 → fixed | Cycles M: baseline / round 2 / fixed |
| --- | ---: | ---: | ---: |
| zoo-deltablue | 9917.43/9917.45 → 9129.46/9129.48 → 9129.47/9129.48 | 7.945% → 7.945% | 2538.93/2555.29 → 2205.72/2223.15 → 2212.01/2223.62 |
| zoo-richards | 7409.19/7409.20 → 7117.99/7118.00 → 7117.99/7118.00 | 3.930% → 3.930% | 1975.61/1998.06 → 1902.87/1904.76 → 1893.61/1904.59 |
| tooling-acorn | 11538.52/11538.55 → 11302.72/11302.73 → 11302.72/11302.74 | 2.044% → 2.044% | 3947.63/4001.06 → 3871.27/3965.85 → 3880.85/3905.63 |

Page load average (1/5/15 min): `14.40/19.65/14.43` → `12.54/18.98/14.29`; tiered workloads: `10.71/18.26/14.13` → `6.53/14.73/13.27`. The shared host was busy; no waiting for quiet. Builds/tests exclude CPU 14 and its SMT sibling. Cycles are variable, particularly Acorn; the instruction result is much tighter.

### Validation and judgement after the fix

The compact/legacy relocation oracle covers all four kinds, repeated and
overlapping writes, descending runs, namespace binding and skipped kinds.
Malformed/truncated tokens, run-count and address/product overflow, and bounds
failures still fail before placement. The seven focused relocation tests pass.
`direct-call-feedback.js` matches its Node stdout in native, infinity-threshold
interpreter, deterministic threshold-2 tiered, and A/B-off modes.

`scripts/agent-cargo.sh test --test js_regressions` passes **1,508/1,508** in one invocation with both default and unoptimized variants ([log](direct-calls-round2/page-attribution/js-regressions.log.gz)). The final seven relocation checks pass ([log](direct-calls-round2/page-attribution/linked-tests-final.log.gz)); all four CLI modes pass ([log](direct-calls-round2/page-attribution/regression-verified-driver.log.gz)). `python3 scripts/agents.py check --path .` exits **0** ([log](direct-calls-round2/page-attribution/agents-check.log.gz)). All use foreground timeouts and the requested 24 GiB, zero-swap scopes. The final source was rebuilt: its entire 44,996,384-byte Rust `.text` section is byte-identical to the first measured fixed build; final measurements identify the rebuilt binary by hash.

**The measured startup objection is resolved:** the fixed page retires 1.15%
fewer instructions than the original baseline, and the three direct-call gains
are retained. This is a positive result under the requested page budget, with
no new feedback memory, scalar ABI, coverage or inlining changes. It is not a
claim of zero active feedback overhead. The full landing checks remain a separate
step; no Test262, push or merge was performed in this follow-up.


---

Raw evidence files over 150 KiB that this note links to (full result sets, per-workload counts, compressed logs) are not on `main`, to keep the repository small. They are on branch `agent/direct-calls` at commit `6169c379`.
