# Zoo performance lane

Base: `6d38b8d1` (merged `test262/trunk` at session start).

## Deliverable: fold redundant numeric conversions

`numeric_locals::inline_int32` folds literal ToInt32 conversions at compile
time and removes immediate i32 -> f64 -> ToInt32 round trips. Dynamic values
keep the existing guarded conversion and general fallback. No execution-policy
default changes, new caches, runtime allocations, or retained roots.

Cost: asm.js repeatedly converts shift counts, masks, and zero literals. Quick
native compilation omits Cranelift constant folding. In zlib's 1.5 KB `a6`
function, 45 of 90 expanded conversion sites had literal operands and two
immediately reconverted an i32 result. The fold emits one i32 constant or keeps
the original i32, instead of executing the conversion guard on every visit.
The remaining split-element helpers still convert their parameter operands.

## Zlib measurements

CPU 14 under `/data/ferro-agents/tools/.measure-cpu-14.lock`; before/after
interleaved, three samples. Before is this worktree's unchanged base CLI.
Inputs are zoo-compare's exact prepared `first/scripts/zlib.js`. Scratch drivers
initialize the same eval source and call `Ya(["0"])` or `Ya(["1"])`; the latter
does 60 compress/decompress cycles. Median whole-process user instructions,
subtracting the zero-work driver to separate preparation from execution:

| Metric | Before | After | Change |
| --- | ---: | ---: | ---: |
| Zero-work driver instructions | 29.285G | 27.563G | -5.88% |
| 60-cycle process instructions | 212.511G | 204.758G | -3.65% |
| Subtracted execution instructions | 183.226G | 177.196G | -3.29% |
| Dynamic native serialized bytes | 6,591,104 | 6,234,752 | -5.41% |
| Exact Zoo zlib score | 1361 | 1479 | +8.67% |

Exact Zoo runs: base 112.48 s, candidate 103.57 s; pinned Zoo QuickJS-NG
69.73 s / score 2192. Scores are single runs; instruction counts are the
stronger repeated evidence. Candidate remains behind QuickJS-NG on zlib.

Warm private-cache `spawnrss` samples: median process minor faults
72,181 -> 71,720 (-0.64%). Peak RSS varied: before 273,500--279,000 KiB,
after 252,260--272,012 KiB. Do not treat this noisy RSS result as an established
resident-memory win. Smaller generated native code is independently measured;
the large typed-array heap, generic numeric dispatch, boxing, and dynamic
compilation remain substantial costs.

The reported zlib stall does **not** reproduce on the session base: the exact
harness completes before this change. The brief's exact older `ee320280` CLI
also completes it: score 1323 in 115.82 s. The original `first/results.json`
records 90-second timeouts, below this measured run time. The historical
1800-second stall remains unexplained; no correctness bug was established.
A one-call driver on the session base completed in 12.85 s.
Bounded function/loop tracing agrees with QuickJS through the first million
inner-loop visits. This branch claims an optimization, not a new correctness
fix for the historical stall.

Raw measurements and drivers: `target/zoo-debug/measure/` (`counts.json`,
`rss-warm.json`, `zoo-after.*`); baseline CLI `target/zoo-debug/ferroscript-before`.
Instruction recipe: `sudo -n perf stat -x, -e instructions:u,cycles:u,page-faults`
around each CLI/driver, pinned and locked as above. Fixed warm runtime caches
are seeded before the RSS comparison.

## Requested report: tiered losses (no policy changes)

At CLI threshold 1000, three-iteration drivers produce these synchronous heat
promotions during execution (all batches here were heat promotions):

| Workload | Batches | Translation + Wasmtime/link |
| --- | ---: | ---: |
| Box2D | 109 | 1122 ms |
| Gameboy | 152 | 1620 ms |
| Mandreel | 65 | 1573 ms |
| PdfJS | 72 | 825 ms |

The normal tiered native compiler uses optimization level None. Changing only
the existing diagnostic flag `FERROSCRIPT_LAZY_TIER=full` gives the following
exact Zoo scores on the candidate (one run each, CPU 14):

| Score | Tiered quick | Tiered full |
| --- | ---: | ---: |
| Box2D | 326 | 2336 |
| Gameboy | 758 | 3492 |
| Mandreel | 448 | 729 |
| MandreelLatency | 1129 | 2909 |
| PdfJS | 556 | 3847 |

Evidence points to poorly optimized promoted native code plus synchronous
promotion stalls, not solely interpreter dispatch. Tier 0 also has no OSR:
backedges record heat for the next entry, so a long current invocation stays
interpreted. The interpreter loop accounts for 1.9%, 3.7%, 7.9%, and 2.0% of
the respective short-driver CPU-cycle samples; those include preparation and
are not steady-state percentages. Default eager compilation pays its native
compile before the Octane timer; tiered promotion pays inside timed work.
Mandreel's latency metric is particularly exposed to these pauses.

Profiles/logs: `target/zoo-debug/measure/{box2d,gbemu,mandreel,pdfjs}-*` and
`tiered-zoo.json`. Follow-up: separate warm steady-state native execution from
promotion latency before changing tiering policy; evaluate full optimization
or a second native tier behind an explicit flag.

## CodeLoad reconnaissance and next step

A driver performing one Closure eval and one jQuery eval took 1.469 s in
default mode versus 0.199 s with existing `--tiered` (single paired run).
Closure: emission pipeline 25.1 ms, Wasmtime 33.0 ms, instantiate <0.1 ms.
jQuery: pipeline 337.4 ms, Wasmtime 487.5 ms, instantiate 0.1 ms; numeric-local
analysis alone was 69.8 ms, lowering 40.3 ms, encoding 31.0 ms. These are phase
measurements, not a CodeLoad score. Parsing is not separately timed here.
Cutting eager lowering/native compilation is the next default-policy task;
interpreting eval by default was explicitly not authorized and was not done.

## Validation / integrator selections

- `int32-conversion-folding`: default + unoptimized, 2/2 passing; shipping CLI
  also passes, including guarded indirect eval.
- Existing `bitwise-number-paths`: default + unoptimized, 2/2 passing.
- Test262 `language/expressions/bitwise-or`: unoptimized, 59/59 passing.
- Optimized Test262 `language/expressions/bitwise-or` and
  `language/expressions/left-shift`: 148/148 passing. Use these two directories
  for lane-check / merge selection.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- No checkpoint gates/full corpora run. Integrator owns those gates.

Risk: shared numeric code generation; modulo folding must retain truncation,
signed wraparound and nonfinite semantics. Regression covers boundary values,
fractions, signed/unsigned round trips, coercion, and eval. No unit format or
cache wire format changed.
