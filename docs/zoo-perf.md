# Zoo performance lane

Session base `fddd50dc`. This follow-up records measurements and clarifies the
Box2D policy concern; it changes no runtime code or defaults. The opt-in
`--eval-tier0` / `FERROSCRIPT_EVAL_TIER0=1` implementation is already complete.
No Test262, merges, pushes, protected-file edits or git stash.

## Required rejection

The batch-315 Crypto compile-RSS rejection of `95740a60` was already addressed
by `a67df565`: release unused compiler-thread arena pages after large whole-module
trees are dropped, before linking/validation. Runtime units retain their path.
[Retirement study](zoo-compile-arena-retirement.md) records the original five-run
least-peak reduction **120744 -> 114092 KiB (-5.51%)**, faults **+0.96%**,
instructions **-0.195%**. No gate changes.

Fresh exact-collector recheck, five interleaved samples, current release:
least peak **114832 KiB**, versus main snapshot **119040 (-3.53%)**; instructions
**+0.233%**, faults **+2.76%**, Wasm output identical in size. Candidate range
**114832–115332 KiB**, main **119040–122612**. Pre-retirement control has one
low sample: current least improves only **0.64%** against it, median **4.80%**.
These are whole-module compiles, separate from page/preparation runtime memory.

## Box2D recheck

[Study and receipt](zoo-box2d-policy-recheck.md), raw work
`target/zoo-box2d-profile/`. Release SHA-256
`f3e576c8e948edf93919e2d6d706b8685b34fcefdefcf4bb7750001f5be83b51`.
All exact binaries/configurations prime their runtime untimed. Cold keeps only
ready runtime artifacts; warm also primes units. Compiler/Rayon budget one.
Counts CPU 24; scores CPU 14 under both host locks. Host shared.

Box2D contains no eval/Function-constructor calls. Diagnostics show no dynamic
compilation or promotion; the flag's worker pool remains unstarted. Script and
runtime Wasm/native cache artifacts are byte-identical between policies.

Eight fixed calls minus setup, three repetitions, G instructions:

| Policy | Cold | Warm |
| --- | ---: | ---: |
| Eager | 14.775282 | 14.772604 |
| Eval flag | 14.774626 | 14.772605 |
| Main probe | 14.766491 | 14.763872 |
| Exact Zoo QuickJS-NG | 10.835590 | 10.835545 |

Flag changes **-0.00444% / +0.0000084%**. This is equivalence evidence, not
a speed win; both policies still cost about **1.36x QuickJS instructions**.
New score medians eager -> flag: **5724 -> 5697 cold / 4817 -> 5049 warm**.
Repeating the exact frozen policy executable gives **5422 -> 5463 / 5899 ->
5802**, ratios **1.008 / 0.984**, versus the earlier cold ratio **0.645**.
The earlier cold loss does not reproduce and cannot be attributed to dynamic
interpretation here. The old samples remain in their labelled study.

Separate cache files initially produced a warm peak difference of 5.4 MiB.
Six same-cache-file controls per policy narrow least peaks to **27728 / 28012
KiB**, faults **3022.5 / 3030**. No retained-memory regression is established;
the separate-file discrepancy remains a measurement limitation.

Current correctness: **36/36 CLI cases**, nine fixtures at eager/eval-only
0/2/inf, including scopes, constructors, async completion, Unicode/source
cache and live/released roots. Focused native-caller Rust policy passes;
encode-checked threshold 2 passes **12 cases / 214 entries / 27 compilations**;
independently linked inf passes **12 cases**, zero regressions or promotion.

## Completed eval policy and recommendation

Keep eval tier 0 opt-in. Direct/indirect eval and all Function constructor kinds
use tier 0 first with the flag, preserve scopes/arguments/strictness/source
reflection, and promote hot supported bodies through bounded managed workers.
Ordinary scripts retain their policy. The independent eval threshold supports
0/2/inf; defaults stay at 1000. See [policy](eval-tier0-policy.md).

Frozen source-cache cohort `2c2b133a...`, three-run CodeLoad medians:
eager **323 / 321**, flag **3390 / 3475**, QuickJS **16827 / 18555**, cold/warm.
Fixed CodeLoad is **5.267 / 5.308G eager**, **0.237 / 0.277G flag**;
flag remains **2.21x / 2.58x QuickJS instructions**. First cold eval/Function
creation **35/29 -> 3/0 ms**, first call **0/0 -> 0/1 ms** (Date.now resolution).
[Refresh](zoo-eval-source-cache-validation.md) records latency, RSS, page,
startup, JSON/template and all 17 scores. Page/startup instructions stay flat;
drained page private-memory differences are below 1 MiB.

Other-16 score means after partial repeated controls were **0.975 cold / 1.011
warm**. All-workload flatness remains unproven. Earlier equivalent-work counts
found Gameboy **+2.216%** and zlib **+14.082%** with the flag. Three zlib runs:
**137.594G eager / 165.334G background / 131.139G synchronous**. Lowering heat
to 32 raised CodeLoad **0.278 -> 0.420G** without helping Gameboy. No OSR;
long active interpreter frames and asynchronous promotion remain real costs.
This Box2D recheck does not remove those reasons to keep the default unchanged.

The completed source-cache optimization (`3e3c9235`) probes Store-local caches
with borrowed UTF-16 before materializing host strings. Repeated ~1 Mi-unit
sources save **8.8–66.1%** instructions depending on shape, with no general
RSS claim. State remains **768 bytes**; no new persistent cache or format.
[Source-cache study](zoo-eval-source-cache.md) preserves its own before/after.

## Earlier standing deliverables and remaining costs

zlib is finite; the initial 90-second timeout was insufficient. Fused integer
element reads in `99b19663` saved **3.80%** steady instructions / **5.14%** faults
versus its session baseline; scores **1296 -> 1431**, QuickJS **2246**.
[Study](zoo-zlib-int32.md).

Native lazy eval scored **364 -> 524**, QuickJS **19648**; it cannot close the
gap. [Study](zoo-eval-release.md). Report-only tiered/default ratios were
**0.576 Box2D / 0.567 Gameboy / 0.552 MandreelLatency / 0.616 PdfJS**;
[evidence](zoo-tiered-losses.md) explains dispatch, next-entry promotion,
worker competition and absent OSR without changing ordinary-script defaults.

Remaining costs include guest UTF-16 staging, complete hashing on cache hits,
miss decoding/parsing, native fallback compilation, dispatch and promotion,
source retained by surviving closures, and live compiler/runtime working sets.
The evidence does not justify a new bridge, broader cache or policy default.
