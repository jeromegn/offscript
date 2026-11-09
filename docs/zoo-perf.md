# Zoo performance lane

Session base `ee40188e`; source change `3e3c9235`. This session continues the already implemented opt-in
`--eval-tier0` / `FERROSCRIPT_EVAL_TIER0=1` policy. Defaults stay unchanged.
No Test262, merges, pushes, protected-file edits or git stash.

## Current change: cached eval source

Probe the existing Store-local linked/expression caches using borrowed UTF-16
bytes before allocating/decoding host Strings. Kind, all caller flags and the
parameter/body boundary remain part of the key. Misses keep the general path;
modules keep host resolution. No new cache, source copy or persistent format.
The regexp-literal fast path stays ahead of hashing, including raw surrogates.
A two-unit comment guard also avoids copying a whole source just to reject it
as a regexp. State remains **768 bytes**; existing release/closure lifetimes and
bounded expression/worker storage are unchanged.

Frozen source-cache policy cohort SHA-256:
`2c2b133a1b7469c76d6ed5418ca5f3554613b90283bd44f67eae43272428bed8`.
CLI **81,416,176 bytes**, **632 bytes / 0.00078%** above own before.
[Study and reproducer](zoo-eval-source-cache.md),
[receipt](benchmarks/zoo-eval-source-cache.json).
Raw work: `target/zoo-eval-key/`; `final/` is the final frozen cohort.

Three repetitions, precompiled/primed runtime per exact binary/configuration,
one compiler/worker. Instructions CPU 24; scores CPU 15 under both host locks.
Host shared. Cold empties ordinary-unit caches but keeps the ready runtime;
warm adds ordinary units. Every process gets a fresh dynamic Store.

| 64 evals, ~1 Mi UTF-16 units | Own before G instructions | Final | Saving |
| --- | ---: | ---: | ---: |
| ASCII comment | 2.251568 | 1.527830 | 32.14% |
| Unicode front / tail | 2.643419 / 2.492597 | 1.770916 / 1.768787 | 33.01% / 29.04% |
| Dense / mixed4 Unicode | 5.297939 / 3.639908 | 1.797777 / 1.564316 | 66.07% / 57.02% |
| Space inside expression | 1.802132 | 1.548547 | 14.07% |
| Leading spaces | 2.892735 | 2.639086 | 8.77% |

Eager mode reproduces the savings. Tiny cases cover native linked and data-only
expression hits; 4 Ki-unit and large cases pass all checksums. The initial
hash-first regexp regression was removed before commit. Final regexp controls
are +0.081% small / +0.0006% large. No general RSS/fault improvement is claimed:
least source peaks differ by <3 MiB; fault changes depend on source shape.

Fixed CodeLoad, own before -> final: eager **5.267115 -> 5.267040G cold**,
**5.307462 -> 5.307536G warm**; flag **0.237327 -> 0.237420G cold**,
**0.276314 -> 0.276503G warm**. The flag miss overhead is **0.039% / 0.068%**;
this is a repeated-source optimization, not a unique-CodeLoad speed claim.
Main `3759cba8` and exact published QuickJS controls are retained separately.

CodeLoad scores before -> final: eager **322 -> 323 cold / 316 -> 321 warm**;
flag **3415 -> 3390 / 3404 -> 3475**; QuickJS **16827 / 18555**. Page/startup
instructions stay flat. Final flag JSON/template adds **0.12% / 0.16%** against
own before. Fixed flag CodeLoad is still **2.21x / 2.58x QuickJS** instructions.

Correctness: **32/32 release CLI** cases at eager/eval-only 0/2/inf; final native
caller policy test passes 2/inf. Final whole modules **6/6**. Final linked
corpora **18 cases each**, threshold 2 encode-checked **971 entries / 221
compilations**, inf independently linked. Earlier full library **470 passed**,
22 ignored. Six native Zoo controls are within **0.0015%** of own before;
flag controls within **0.0040%**. All twelve portable Wasm controls match.

## Late compile-RSS rejection

The post-commit note rejected earlier `95740a60`, batch 315, for Crypto compile
peak RSS +6.0%. The final fix releases unused compiler-thread arena pages after
large whole-module trees are dropped, before linking/validation. Runtime units,
WAT output, allocator selection and execution policy keep their existing paths.
Current release SHA **a77894f6...**, **81,308,800 bytes**. Five exact-collector
Crypto samples: least **120744 -> 114092 KiB (-5.51%)**, faults **+0.96%**,
instructions **-0.195%**. Across eight inputs and one/two compiler threads,
fault growth is at most **1.87%** and instructions do not increase. Base's
earlier encoding peak still dominates; no base peak-RSS win is established.
Final checks: **32 CLI / 6 whole modules / 18 linked cases at each threshold**.
[Retirement study](zoo-compile-arena-retirement.md) and its receipt record the
new binary separately from the frozen all-17 policy cohort. No gate edits.

## Policy decision and remaining work

Keep eval tier 0 opt-in. The prior full all-17 study completed every score;
other-16 flag/eager geometric means were **1.015 cold / 0.977 warm**.
All-workload flatness was not established. Fixed Gameboy added **2.216%**, zlib
**14.082%**. Three zlib repeats were **137.594G eager / 165.334G background /
131.139G synchronous**; synchronous latency remains unmeasured. Lowering heat
from 1000 to 32 increased fixed CodeLoad **0.278G -> 0.420G**, without helping
Gameboy. No OSR. [All scores](zoo-eval-tier0-results.md),
[policy](eval-tier0-policy.md), [prior validation](zoo-eval-followup-validation.md).
Fresh all-17 scores complete; other 16 were sampled once per visit, with two
additional Box2D/TypeScript repetitions. With their medians substituted, the
flag/eager mean is **0.975 cold / 1.011 warm**; all-workload flatness is
still unproven. Drained page private memory adds <1 MiB against own before.
Cold Box2D remains **0.645x** eager in three-run medians (warm **0.937x**);
profile that dynamic path before considering a broader rollout. TypeScript's
initial loss does not reproduce in its three-run medians.
Final cold eval/Function creation is **35/29 -> 3/0 ms**, first call **0/0 ->
0/1 ms** (Date.now resolution). [Refresh](zoo-eval-source-cache-validation.md).

Remaining costs: guest UTF-16 staging, complete hashing and whitespace probing
on each request; unique-source decoding/parsing; bytecode/dispatch, native
fallbacks and promotion. Surviving closures retain required source/scope. The
current evidence does not justify a new bridge or broader cache architecture.

## Earlier standing deliverables

zlib is finite; the initial 90-second timeout was insufficient. Fused integer
element reads in `99b19663` saved **3.80%** steady instructions / **5.14%** faults
versus its session baseline; scores **1296 -> 1431**, QuickJS **2246**.
[Study](zoo-zlib-int32.md).

Native-only lazy eval with one-function batches scored **364 -> 524**, QuickJS
**19648**; it cannot close the gap. [Study](zoo-eval-release.md).

Report-only large-program tiered/default ratios: **0.576 Box2D, 0.567 Gameboy,
0.552 MandreelLatency, 0.616 PdfJS**. Dispatch, next-entry promotion, worker
competition and no OSR explain the limitations. [Evidence](zoo-tiered-losses.md).
