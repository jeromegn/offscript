# Function-call runtime lane

## Scope and method

Session starts at adb71b55. Authorized merge of test262/trunk 9035b546 is
43d41466; conflict resolution retains both runtime-perf measurements.
Frozen main probes are 3759cba8. Main comparisons include inherited changes;
same-profile comparisons with the merged start isolate this session.
No Test262, pushes or protected-path edits. GC layouts and unit formats are unchanged.

Builds use agent-cargo and the shared build slots. Runtime-loop and release
emit identical runtime Wasm and native text hashes; their whole-process
instruction counts must be compared within a host profile. Every binary and
configuration has its runtime prepared untimed; warm runs prime units too.
Micro, preparation and Zoo gate counts are three-run instruction medians on
CPUs 20–29. Matrix counters are one pass per build, repeated across builds.
997-Hz event samples estimate helper self instructions, not call counts.
Known-count drivers make 200,000 calls (construction: 100,000).
Wall scores hold CPU 14/15's measurement lock; this is a shared host.

Generate drivers: `python3 bench/workloads/runtime-calls/driver.py --out DIR`.
Raw data: target/runtime-calls/session3 and target/runtime-loop-work/calls3-*.
The final sampled top 50 is in docs/runtime-perf.md and
calls3-release-final5/report.md. Earlier session details remain at adb71b55.

## Commits and isolated benefits

| Commit | Change | Instructions saved per call |
| --- | --- | ---: |
| cf11ee76 | Bulk Function.call / prelude invoke suffix copying | 38 / 167 / 886 at arities 4 / 8 / 32 |
| fb6a342d | Scalar forwarding for small Function.apply lists | 132 / 167 / 240 at arities 0 / 1 / 4 |
| 762d61cc | Fixed native argument-buffer initialization | 45 / 32 / 42 / 52 at arities 1 / 2 / 3 / 4 |
| 979b5be5 | Fixed small arguments snapshots | 60 / 58 / 56 / 56 at arities 1 / 2 / 3 / 4 |
| 1a8e6b62 | Direct local mapped-arguments reads | 260–265 per five-formal invocation; ~52 per helper call |

Bulk copying keeps an independent suffix. The existing empty-buffer pass
already shared the initial empty buffer; this change does not reduce its
allocation count. Native constructors and snapshots initialize references
at allocation instead of null fill plus checked writes/copy. Their allocation
counts, object sizes, element identity and snapshot independence stay intact.
Zero snapshots share the immutable empty buffer; larger snapshots keep bulk copy.

Apply reads length once, then indexed properties exactly once in order.
Small lists and immutable PLAIN targets use the explicit-receiver scalar
frontend, preserving strictness, realms, arrows, budget and exception handling.
A target with a scalar body avoids one temporary JSArgs array. Other targets
can still materialize that buffer in the existing ABI fallback. Wide lists
and protocol observers keep the original inline loop. The initial observer
fallback guard cost was ~12 instructions/call (+0.39% in one driver); the final
snapshot/mapping changes more than recover it there. An extracted general
fallback cost 44–51 extra instructions/call and was rejected. Hoisting the
callee cast increased wide-list spills and was also rejected.

The mapped-read guard accepts only a directly stored local ArgumentsObject.
Globals and indirect entries retain the general reader, including module
imports, global property aliases and TDZ checks. No cache, pool, global root,
new layout or extra retained capacity is introduced. The five-formal driver
makes five fs_map_argument calls per invocation. Argument-binding and formal
slot lookups remain; only redundant general value reads are bypassed.

Native arity-3 constructor: 472 -> 323 B, frame stays 64 B. Mapped helper:
715 -> 945 B, frame stays 80 B. Final native text is 8,585,216 B, unchanged
versus merged start (-20,480 B vs main). Serialized image +256 B vs start;
portable Wasm +428 B. Less transient work does not establish lower RSS.

## Final release versus frozen main

| 200k-call driver | Main / final M instructions | Delta |
| --- | ---: | ---: |
| Function.call, 32 arguments | 685.115 / 507.775 | -25.88% |
| Function.apply, one argument | 431.963 / 398.355 | -7.78% |
| Native Proxy setter, four arguments | 411.945 / 400.557 | -2.76% |
| Escaping arguments, one actual / five formals | 696.578 / 619.867 | -11.01% |

These final comparisons include inherited work; isolated benefits are above.
The final fallback audit uses a PLAIN target reading formal five, which lacks
a scalar body: narrow apply lists of 0/1/4 improve 7.14/8.27/10.80% vs main,
with assertions for both the missing formal and the five-argument buffer path.
Raw: calls3-release-micro-{main,candidate}, calls3-release-wide-body-*.

Twenty-workload matrix: same-profile 254.075589 -> 254.071820G (-0.0015%,
effectively flat). Final release vs main: 265.810771 -> 252.257778G (-5.10%),
mostly inherited changes. A single warm page pass is +0.56%; tiering varies.
Three-run cold-page counts below are flat. Runtime-loop and release hashes
match for the final code, including the mapped-arguments guard.

Zoo gate, zero-work subtraction, three medians: Richards -1.17%, DeltaBlue
-1.54%, Crypto -4.01%, RayTrace -1.91%, NavierStokes -7.26%, Splay -0.17%.
Warm timed score deltas: Richards +3.25% (7 pairs), DeltaBlue +0.35%,
Crypto +5.05% (5 pairs), RayTrace +0.49%, NavierStokes +9.11%, Splay +2.00%
(5 pairs), SplayLatency +35.49% (5 pairs; unstable). Initial three-pair results
were Richards -7.80%, Crypto +68.08%, Splay +21.79%, SplayLatency +8.44%.
These large changes on repetition show host noise; instruction counts are primary.
Raw: kernels/results.json, scores*/results.json under the session directory.

## Memory and preparation

Release, runtime ready, three medians; RSS is the least of three, faults are
whole-process rusage counts from separate pinned spawnrss runs. Private page
peaks are sampled at 1 ms. Small RSS differences under ~3 MiB are noise.

| Workload | Main/final G instructions | Main/final least MiB RSS | Main/final faults |
| --- | ---: | ---: | ---: |
| print preparation | .060814/.060800 | 28.33/30.79 | 1,558/1,507 |
| base preparation | .933136/.933986 | 57.32/54.99 | 9,968/9,895 |
| TypeScript preparation | 1.351349/1.352460 | 78.05/76.59 | 17,157/17,166 |
| Cold tiered page | 1.153694/1.153624 | 64.45/64.23 | 11,326/11,347 |
| CLI print startup | .026075/.026089 | 18.91/20.06 | 1,091/1,101 |

Page private-peak medians: 62.36/62.33 MiB. No resident-memory win is claimed.
Raw: metrics/results.json. Direct QuickJS-NG comparison, three medians,
CPU-14 lock, runtimes ready (MiB RSS, rusage faults):

| Workload | Wall ms F/Q | RSS F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| base preparation | 130/164 | 59.8/34.9 | 9,923/8,629 |
| TypeScript preparation | 201/235 | 81.9/66.2 | 17,138/16,663 |
| Cold page | 163/180 | 64.1/35.0 | 11,395/8,680 |

Raw: vsq/vs-quickjs.json. Startup and RSS still trail QuickJS; the overnight
all-axes goal is not met. These timings are shared-host observations.

## Validation and next costs

Final code: 467 library tests pass, 22 intentionally ignored. Fourteen focused
whole-module default/unoptimized variants pass with encode checking. Final
combined threshold-2 selection: 20 cases, 206 entries, 102 compilations, zero
failures. Independently linked threshold-inf: 20 cases, zero regressions.
Coverage includes 0–40 arguments, snapshots, alias mutation, duplicate formals,
shadowing, descriptors, strict/sloppy/arrow receivers, getter order, nested apply,
proxies/revocation, bound targets, realms and generic wide-body forwarding.
No Test262 suite was run. agents.py check passes.

Remaining: six arguments-binding lookups plus formal lookups per five-formal
mapped invocation; an explicit immutable mapping plan could reuse this work.
Escaping scalar calls still need incoming storage plus an independent snapshot;
removing one needs an ownership-aware entry that handles native buffer reuse.
Numeric call arguments still box; the one-argument split dispatcher retains a
128-byte frame and substantial root spills. These need measured ABI work.
Property/method lookup belongs to props. Fixed runtime/startup memory remains.
