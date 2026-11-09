# Function-call runtime lane

## Current session

Starts at 71afafdf, with merged runtime work through 3759cba8. The frozen
`ferroscript-main` and `tier0_prepare-main` probes currently point to 3759cba8;
9ac4339f is the older overnight reference. Changes below are isolated against
this session's starting build unless marked otherwise. No Test262 is run.

Build through `scripts/runtime-loop.sh --build-only`; the wrapper uses
agent-cargo and the shared slots. Runtime-loop and release generate identical
runtime Wasm/native code (verified in the previous session). Every configuration
has its runtime prepared untimed. Warm numbers also prime script units.
Instructions are whole-process perf stat medians, CPUs 20–29, no timing lock;
helper self instructions use 997-Hz instruction-event samples and perf-map names.
Sampling cannot establish call counts or instructions/call. Microbenchmarks make
200,000 calls and use exact instruction deltas for per-call savings.

Drivers: `python3 bench/workloads/runtime-calls/driver.py --out DIR`.
Data/snapshots: `target/runtime-loop-work/calls2-*`;
scripts/logs: `target/runtime-calls/session2/`. Complete starting top 50:
`calls2-baseline/report.md`. The 20-workload matrix is 15 Zoo drivers (17 scores),
PLB binarytrees/nbody/spectral-norm, page and startup. Array-selected callees
avoid named-call specialization. All scratch stays in this worktree.

## Bound calls

The scalar code table now has a dedicated BoundFunction entry. Ordinary calls
with at most four combined prefix/actual arguments concatenate their references
in scalar parameters, avoiding the incoming JSArgs array and, for a nonempty
prefix, the second concatenation array. Existing protocol dispatch still owns
the bound function's context and depth budget. The target uses the ordinary
explicit-receiver scalar frontend. Construction/non-null metadata and wider
lists retain BoundFunction_invoke, its overflow check and new.target handling.
No record layout, retained root, pool or cache changes. The immutable bound
prefix stays independent from each observable arguments object.

| 200k-call driver | Before M instructions | After M | Delta | Saved/call |
| --- | ---: | ---: | ---: | ---: |
| No prefix, one actual | 297.417 | 245.789 | -17.36% | 258 |
| One prefix, one actual | 336.021 | 247.595 | -26.32% | 442 |
| Four prefix, four actual (fallback) | 368.989 | 374.590 | +1.52% | -28 |

The fallback's extra inspection costs 28 instructions/call; this is a measured
tradeoff, not a universal call speedup. Matrix total: 267.03599 -> 267.04168G
(+0.0021%, noise). Page .43805 -> .43881G (+0.17%); startup effectively unchanged.
A reference-call fallback saved another 5–6 instructions on small bound calls,
but added 84 instructions on wider calls (+4.55%); rejected.
Lower allocation traffic is expected; no general peak-RSS reduction is claimed.

Validation: scalar-bound-calls passes default and unoptimized whole modules with
encode checking. Filtered tier-0 at threshold 2 passes scalar-bound-calls,
tail-bound-new-target and tier0-arguments in both options. Tests cover 0–5 bound
and actual arguments, snapshots, strict/sloppy/arrow receivers, nested binding,
exceptions, construction, derived construction, and evaluation order.

## Bind-time fallback selection

The bind result uses the existing entry for prefixes wider than four, or for
zero-prefix targets without the immutable PLAIN marker. Eligible targets use a
new generic alias whose scalar table entry forwards directly. Choice happens
once before the result escapes; no field, cache or per-call flag is added.
This fixes a measured 2.16% regression for zero-prefix targets exposing arguments:
689.352 -> 689.493M instructions (+0.02%, noise). One-prefix escaping targets:
749.195 -> 730.472M (-2.50%, 94 instructions/call). Scalar targets still save
258/442 instructions per call; the eight-argument fallback costs 25–31 extra.
Data: calls2-guard3 and calls2-bound-escape-before. Final 467 library tests pass;
expanded scalar-bound-calls passes both options, including proxies/revocation,
builtins and strict arguments reflection. Runtime-loop/release Wasm and native
text hashes and serialized sizes match exactly for this final code.

The old batch-300 rejection at 8f6ba90c was Crypto compile RSS +6.5% (another
trial +2.4%). Twenty-one paired final-release compiles against frozen 3759cba8:
least 114,880/117,844 KiB (+2.58%); medians 121,336/122,288 KiB (+0.78%);
median faults 22,808/22,606. No persistent over-budget RSS regression reproduced.
Raw samples: target/runtime-calls/session2/crypto-memory{,-repeat}/results.json.

## Four-argument entries

Constant count 4/null metadata now uses fs_call_scalar4 (and its split-result
variant), extending the existing 0–3 specialization. No argument layout or
observable evaluation changes. Three-run medians for 200,000 calls:
scalar4 213.191 -> 212.616M instructions (-0.27%, ~3/call); numeric-return4
87.537 -> 86.147M (-1.59%, ~7/call). Data: calls2-four-before/after.
Whole-module scalar-call-four passes both options with encode checking;
threshold-2 corpus and the combined-call-cleanup Rust test pass.

## Receiver prototype initialization

fs_new_instance now allocates with the final prototype instead of allocating a
default Object and replacing its prototype. The property/realm/cache checks stay
in place; receiver allocation no longer roots an unfinished object across the
slow prototype lookup. Object layout, allocation count and constructor metadata
are unchanged. Ordinary construction: 144.761 -> 144.157M instructions for
100,000 calls (-0.42%, ~6/call); class construction is unchanged (existing inline
path). Data: calls2-construct-before/construct3. A shared allocation block also cuts
the helper 2,222 -> 1,566 native bytes and its frame 144 -> 128 B (the first
version grew to 2,651 bytes/208 B). A flag-based join was 2 instructions/call
slower and was replaced with a single-exit lookup. Eight construction regression variants
pass with encode checking. No memory-size improvement is attributed to this.

## Earlier landed work

| Commit | Change | Isolated effect |
| --- | --- | --- |
| 978bdeb7 | Fixed argument-array initialization | 45/60/75/90 instructions saved per escaping call with 1/2/3/4 args |
| fbce0403 | Split ordinary numeric results without private-tag test | 17 instructions/call saved |
| bf3783aa | Small-arity split-return entries | Another 16/19/15/11 instructions for arities 0/1/2/3 |
| 1cd6e78c | Unmapped arguments retain a realm intrinsic | Releases callee closures and captured data |
| 2c9b0b09 | Shared empty arguments snapshots | 82 instructions and one GC array allocation saved per empty object |

Previous session's 20-workload aggregate: 277.06819 -> 276.48942G (-0.21%).
Mandreel -0.82%, DeltaBlue -0.80%, PDF.js -0.81%, Raytrace -1.13%; warm tiered
page .44352 -> .43924G (-0.97%). Native text +4,096 B (+0.048%); portable Wasm
+404 B; serialized image +9,200 B. Nonempty snapshots still copy for independent
mutation and native buffer reuse; their empty check costs ~3 instructions.

The retained-closures probe holds 256 strict arguments objects from callees
capturing 64-KiB buffers. Around 1cd6e78c: live heap after full GC
17,205,064 -> 354,024 B (-98%); least peak RSS of five 49.98 -> 30.36 MiB;
median faults 6,590 -> 1,639; median instructions 44.934 -> 37.085M.
These are retention-workload measurements, not general page-memory claims.

Previous final release versus pinned **9ac4339f**, including inherited work:

| Workload | G instructions main/final | MiB RSS main/final | Faults main/final |
| --- | ---: | ---: | ---: |
| print preparation | .07834/.06159 | 30.8/29.5 | 2,223/1,579 |
| base preparation | .93173/.93238 | 75.9/58.6 | 19,197/9,989 |
| TypeScript preparation | 1.38575/1.34695 | 99.8/79.8 | 26,503/17,209 |
| Cold tiered page | 1.15937/1.14764 | 64.7/65.2 | 17,044/11,310 |

RSS is least of five, faults medians, instructions medians of three. Page private
RSS/dirty sampling did not establish a lane-specific memory improvement.
Original Zoo scores on a locked CPU were noisy: Richards +6.47%, DeltaBlue
-4.81%, Crypto -5.91% (repeat +7.34%), Raytrace -1.20% (earlier repeat +4.32%),
Navier-Stokes +1.08%, Splay +12.92%, SplayLatency +2.96%.

Previous QuickJS-NG head-to-head, three medians, locked CPU 14, runtime ready:
base 115/146 ms, 55.5/34.9 MiB, 10,041/8,630 faults; TypeScript 171/212 ms,
78.4/66.2 MiB, 17,249/16,665 faults; cold page 134/157 ms, 64.4/35.1 MiB,
11,397/8,677 faults. Includes inherited work; startup and overall RSS still trail
QuickJS. Raw: `target/runtime-calls/vsq-final5/vs-quickjs.json`.

Previous validation: 466 Rust library tests pass (22 ignored), twelve focused JS
cases in both options; encode-checked corpus threshold 2 (12 cases) and inf
(14 cases); all four realm tests. See logs under target/runtime-calls.

## Next costs

Nonempty observable arguments snapshots/objects, Number boxing on call arguments,
and dispatch frame/root spills remain. Method lookup belongs to props. Shared runtime/compiler cost
and small-process RSS noise need separate accounting; fewer allocations alone
do not establish lower resident memory.
