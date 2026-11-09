# Function-call runtime lane

Session 9 commits: 7d49e1fb (requested trunk merge), 1abcba1b (agnostic named
calls), 14f05272 (guarded methods). No Test262 runs. Raw data/scripts are in
`target/runtime-calls/session9` and `target/runtime-loop-work/calls9-*`.
Frozen main CLI SHA: 3b5e5455b04111f5; own release: cd2cf42564730aef.

## Strictness-independent named calls

Named direct calls select a separate guard when existing analysis proves
AGNOSTIC. It still checks actual code identity, realm, PLAIN and AGNOSTIC.
Rebinding and other callees keep the general fallback. Context-sensitive
functions keep their existing guard. No new JS object, argument copy, retained
root or per-call allocation is introduced; the unit cache identity is bumped.

Ready runtime/units, 200,000 calls, medians of three instructions:u samples,
CPUs 20–29. Isolated runtime-loop before/after; per-call figures are estimates.

| Driver | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| Sloppy caller / strict identity | 65.930 | 42.329 | 118.00 |
| Strict caller / sloppy identity | 65.728 | 41.916 | 119.06 |
| Sloppy caller / strict receiver | 65.731 | 42.327 | 117.02 |
| Strict caller / sloppy receiver | 67.931 | 42.939 | 124.96 |
| Sloppy caller / strict closure factory | 104.394 | 77.574 | 134.10 |
| Strict caller / sloppy closure factory | 104.399 | 77.583 | 134.08 |

Same-strictness identity/closure calls save about 2–3 instructions/call;
arithmetic and property-write controls stay within 0.05 instructions/call.

## Guarded method calls

Class installation supplies property-name hints for anonymous methods.
Property reads still run once. Guards check the returned value, code, realm,
protocol flags and that it is not a lexical-this arrow. Successful calls pass
its actual scope and receiver. Conflicting hints are discarded. Context-sensitive
methods require proved matching caller strictness; unknown/mismatching callers
keep the ordinary dispatcher. The rejected unconditional trial added 37–40
instructions/call to mismatches. Names are materialized only for surviving
candidates; the borrowed strictness index is created on first eligible use.
Both indexes are compiler temporaries, with no retained JS roots or instance fields.

Same fixed work, compared with the named-call commit:

| Driver | Before M | Final M | Saved/call |
| --- | ---: | ---: | ---: |
| Named method, sloppy, no arguments | 90.915 | 80.329 | 52.93 |
| Named method, strict, no arguments | 86.315 | 69.126 | 85.95 |
| Class method, strict, no arguments | 92.429 | 74.646 | 88.91 |
| Class method, strict, one argument | 119.033 | 102.654 | 81.90 |
| Static method, strict, no arguments | 187.999 | 170.407 | 87.96 |
| Captured method, strict, no arguments | 160.024 | 143.441 | 82.91 |

Mismatch/dynamic controls stay within 0.13 instructions/iteration. Counts above
include fixed process work. A separate 200k/400k slope check subtracts that work:
identity 193.96 -> 76.00 instructions/call (117.96 saved); class method 326.00 ->
237.05 (88.95 saved). Mismatch/dynamic slopes differ by only +0.02/+0.05.

## Matrix, code size and correctness

Isolated 20-workload matrix: 226.303371 -> 226.311649G (+0.00366%, flat).
TypeScript -0.091%; code-load +0.257%; warm page +0.135%; startup -0.130%.
Release vs supplied main: 246.039726 -> 223.480020G (-9.17%, includes inherited
trunk work). This session's call changes do not explain that broad improvement.
Updated top-50 helper shares, calls and self instructions/call: runtime-perf.md.
Diagnostic entry counts cover 19 workloads; spectral-norm lacks SharedArrayBuffer
only in the diagnostic, and passes through the normal CLI. Counts omit unit-local
helpers and are lower bounds. Separate counting preserves normal measured code.

Runtime Wasm stays 1,577,567 B; native text 8,630,272 B; image 12,320,256 B.
All three are byte-identical before/after. Twenty cached raw units add 46,290 B
(+0.15%); 38 cached native images add 344,064 B of text (+0.23%). These are cache
artifact totals, not resident-memory measurements. Iteration/release runtime
Wasm/native text, all 20 unit Wasm files and all 19 available native unit text
sections match byte for byte. Receipts: unit-code-proof.json and artifacts.json.

477 library tests pass, 22 ignored; 12 default/unoptimized JS variants pass.
Encode-checked threshold-2 corpus: eight cases, 170 entries, 102 compilations,
zero failures. Independently linked inf corpus: eight cases, zero regressions.
Regressions cover receivers, primitives, captured scopes, getter snapshots,
rebinding, arrows, proxies, bound/non-callable replacements, numeric returns,
arguments observers, strictness-sensitive writes, throws and budget restoration.
`agents.py check --path .` passes. No protected files or agent scripts changed.

## Preparation and memory

Three samples, ready runtime; page units reset each time. RSS is median MiB;
faults are whole-process rusage medians. Main/current includes inherited work.

| Workload | G instructions main/current | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| Startup | 0.026203/0.026241 | 20.27/16.20 | 1,104/1,138 |
| Bowser print | 0.060883/0.060934 | 27.96/30.20 | 1,593/1,544 |
| Base prepare | 0.933320/0.930849 | 57.09/59.82 | 9,930/9,944 |
| TypeScript prepare | 1.351540/1.349388 | 78.46/80.53 | 17,187/16,994 |
| Cold page | 1.151443/1.154465 | 65.14/64.28 | 11,335/11,383 |

Cold page sampled private peaks: 63.42/62.24 MiB. No RSS improvement is claimed;
small-process variation and inherited changes prevent isolated attribution.
The memory gap remains. Runtime compilation is excluded from all measurements.

## Zoo and QuickJS

Zoo instructions subtract zero-iteration setup; medians of three samples.
Scores use three alternating pairs, original harness, CPU 15 measurement lock,
shared host, with untimed priming. All comparisons below include inherited work.

| Zoo | Instructions vs main | Timed score vs main |
| --- | ---: | ---: |
| Richards | -18.27% | +21.01% |
| DeltaBlue | -10.74% | +11.33% |
| Crypto | -1.26% | -0.72% |
| RayTrace | -1.92% | +9.27% |
| NavierStokes | -0.61% | +9.04% |
| Splay | -0.64% | +2.09% |

SplayLatency score: +4.12%. QuickJS comparison uses the supplied harness,
seven runs, ready runtimes, cold page units, CPU 15 lock, shared host; RSS is least.

| Workload | Wall F/Q s | Least MiB F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| Base | 0.145/0.189 | 59.8/34.9 | 10,016/8,631 |
| TypeScript | 0.247/0.273 | 81.0/66.2 | 17,226/16,666 |
| Cold page | 0.172/0.193 | 65.0/35.0 | 11,411/8,680 |

## Remaining costs

Cross-unit method calls, ambiguous names and dynamic object methods retain the
general dispatcher. Numeric argument boxing, padded scalar ABI stack slots and
construction metadata remain; sharing metadata requires an aliasing proof because
`super()` mutates it. Generic call/apply forwarding previously taxed arguments
observers; choose a separate entry at bind time before retrying that design.
