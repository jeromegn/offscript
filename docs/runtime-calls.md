# Function-call runtime lane

Session 8 begins with fc61059e: requested trunk merge resolved, both reports
retained. All scratch and raw receipts are under target/runtime-calls/session8
and target/runtime-loop-work/calls8-*. No Test262 runs.

## Source calls without a strictness switch

Source closures reuse the existing AGNOSTIC flag when their bodies neither
read strictness nor dispatch JS calls whose fast paths depend on it. The
second condition preserves one caller switch across nested call/getter/coercion
loops. Runtime helper effects come from the existing graph scan. Protocol
observers are omitted from the new context-name list because they already
reject plain calls. The graph reuses its propagation queue.

The context names stay in mapped manifest text. Only unit compilation builds
a temporary borrowed lookup set; cached-unit processes allocate no owned name
set. The manifest is shared through Arc. Manifest version 15 and lazy cache
identity v130 invalidate older metadata. No JS object field, argument copy,
per-call allocation, growing cache or persistent JS root is added.

Ready runtime, primed units, 200,000 calls, medians of three instructions:u
measurements on CPUs 20–29; no lock needed. These are isolated before/final
same-profile comparisons, not supplied-main attribution.

| Driver | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| Sloppy caller / strict identity | 141.550 | 129.948 | 58.01 |
| Strict caller / sloppy identity | 141.758 | 130.145 | 58.06 |
| Sloppy caller / strict receiver | 141.551 | 129.938 | 58.07 |
| Strict caller / sloppy receiver | 167.358 | 155.744 | 58.07 |
| Sloppy caller / strict closure factory | 158.336 | 146.716 | 58.10 |
| Strict caller / sloppy closure factory | 158.547 | 146.934 | 58.07 |
| Sloppy outer / sloppy getter wrapper | 224.982 | 207.580 | 87.01 |
| Strict outer / sloppy getter wrapper | 236.992 | 219.584 | 87.04 |

Same-strictness, property writes, arithmetic and wide-call controls stay flat
(within 0.13 instructions/call). The first conservative prototype had no gain;
the broader prototype moved switches into nested calls and was discarded.
Only calls8-compact and calls8-context-guards-final represent the final policy.

Isolated 20-workload matrix: 249.569622 -> 249.591985G (+0.0090%, flat).
Release vs supplied main: 246.032092 -> 246.063922G (+0.0129%, includes inherited work).
Isolated warm-page instructions increase 0.68%; cold release page vs main
increases 0.33%. Unit compilation still builds a temporary context-name index.
Optimized metadata: 1,527 names / 40,766 bytes of mapped text; unoptimized:
1,493 / 29,520. This is bounded by runtime functions and shared per runtime.
Runtime native text stays 8,609,792 B; Wasm +44 B; serialized image unchanged.
Iteration/release runtime Wasm and native text match exactly. All 20 common
unit Wasm bodies and 19 native unit text sections also match.

Frozen main CLI SHA: 3b5e5455b04111f5; own release: 250da0869b8f7c9f.
Final data: calls8-source-shipped, calls8-compact-isolated and session8/metrics.
Host CPU preparation is not included in runtime-precompiled measurements.

## Preparation and memory

Three samples, ready runtime; page unit caches reset for each measurement.
RSS is median MiB; faults are whole-process rusage medians. Shared host.
Before/after below means supplied main/current, rather than isolated attribution.

| Workload | G instructions | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| Startup | 0.026170/0.026193 | 15.86/19.61 | 1,131/1,105 |
| Bowser print | 0.060887/0.060907 | 26.63/31.71 | 1,595/1,485 |
| Base prepare | 0.933596/0.934762 | 56.10/61.54 | 9,979/9,867 |
| TypeScript prepare | 1.351361/1.352755 | 77.24/82.98 | 17,005/17,072 |
| Cold page | 1.145964/1.149697 | 63.84/64.24 | 11,334/11,332 |

No RSS win is claimed. Nine isolated same-profile startup pairs show
15,772 -> 15,816 KiB (+44 KiB) and 1,181 -> 1,183 faults. Supplied-main
RSS differences include inherited work and several MiB of host variation.
Cold page sampled private peaks: 61.55/61.85 MiB. The memory gap remains.
No new JS object layout, persistent JS root, argument buffer or call-time copy.

| Workload | F / QuickJS G instructions | Least MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| Base | 0.9348/1.6173 | 61.1/34.9 | 9,867/8,562 |
| TypeScript | 1.3528/2.2923 | 83.0/66.2 | 17,072/16,594 |
| Cold page | 1.1497/1.6581 | 64.0/35.0 | 11,332/8,607 |

QuickJS uses the supplied compile/run probes. Instruction counts, RSS and
faults use CPUs 20–29 without locks. No uncontrolled wall times are reported.

## Correctness and Zoo

Final library: 477 passed, 22 ignored. Twelve focused default/unoptimized JS
variants pass; eight encode-checked threshold-2 cases and eight independent
inf cases pass. Final cached tier 0 run: 170 entries, zero new compilations;
the first fresh six-case run had 144 entries and 48 compilations. Mapped
manifest replacement/clone/eviction passes. No Test262 was run.

| Zoo | Instructions vs main | Timed score vs main |
| --- | ---: | ---: |
| richards | -0.004%  +0.68% |
| deltablue | -0.121%  -1.55% |
| crypto | +0.000%  +29.57% |
| raytrace | -0.399%  -8.90% |
| navier-stokes | +0.000%  -14.75% |
| splay | -1.303%  -16.07% |

Setup-subtracted fixed-work instructions: three samples, ready runtime/units.
Timed scores: medians of three alternating pairs, original harness, CPU 15
measurement lock held, shared host, with untimed priming. SplayLatency score:
-31.78%. Large positive/negative wall swings are not explained by the nearly
flat instruction counts. Slow cases are repeated in session8/scores-repeat.*;
no wall-time win is claimed. One reversed-order repeat gives NavierStokes
+1.55%, Splay +0.44%, SplayLatency +1.79%; RayTrace remains -27.18%.
RayTrace timing versus its -0.40% instruction delta is unresolved.

## Rejected trial and next helpers

Generic call/apply/bound forwarding saved 67–90 instructions/plain call but
added 18–40 for arguments observers; a marker guard still added 19–31. The
generic helper and compiler whitelist changes were restored before final builds.
The native miss cost is not yet attributed. Select a distinct entry once at
bind time before retrying, preserving the existing observer entry unchanged.
The retained generic-call-context.js covers receivers, arrows, throws, proxies,
new.target, snapshot independence and 256-argument lists.

Named identity calls still pay 113 instructions/call across strictness modes
(200k-call controls: 52.48M same / 75.08M opposite). fs_direct_target rejects
strictness mismatches even for AGNOSTIC bodies. A separately selected guard
for proved agnostic targets could remove that cost without taxing other calls.
Numeric argument boxing, padded scalar ABI spills and construction metadata
also remain. Sharing metadata requires an aliasing proof: super() mutates it.
