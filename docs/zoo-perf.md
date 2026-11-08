# Zoo performance lane

Session base: `f9dee7d3`; merged `30743a65` before handoff (PLB tools/docs only).

## Deliverable: cheaper native numeric analysis for CodeLoad

`numeric_locals` runs fixed-point analysis rounds and a rewrite for each native
function. It previously cloned each scalar instruction into a separately
allocated vector on every round, and allocated a split-off operand vector at
nearly every consuming instruction. Producer groups now borrow unchanged input
instructions, materializing owned code when a rewrite needs it. Removing an
instruction can shorten the borrowed slice without allocating. Operand scratch
capacity is reused within one instruction list and released with that list.
The invariant typed/numeric-return callee-tracking check now runs once per pass
instead of interning a name and looking up its arity at every instruction.

Numeric facts, rewrite decisions, evaluation order, and ABI stay the same.
Borrowed groups cannot escape analysis; the final output owns its instructions.
There are no new caches, persistent pools, or roots. Remaining costs include
control-flow analysis/output construction, other emission passes, and native
compilation. No execution-policy or tiering default changed.

## CodeLoad measurements

CPU 14, `/data/ferro-agents/tools/.measure-cpu-14.lock`, three interleaved runs,
one compiler thread, same CLI user, private warmed caches. Before/after CLIs
both use the agent `test262` profile. Sources are the exact zoo-compare prepared
CodeLoad script; the fixed driver runs one Closure eval and one jQuery eval.
Subtract its zero-eval counterpart to separate startup from eval work.

| Metric | Before | After | Change |
| --- | ---: | ---: | ---: |
| Zero-eval process instructions | 0.068816G | 0.068808G | effectively unchanged |
| One-pair process instructions | 8.136931G | 7.850983G | -3.51% |
| Subtracted eval instructions | 8.068115G | 7.782175G | -3.54% |
| jQuery numeric analysis CPU | 49.2 ms | 34.8 ms | -29.3% |
| jQuery emission pipeline CPU | 205.1 ms | 189.0 ms | -7.85% |
| Exact Zoo CodeLoad score (median) | 251 | 254 | +1.20% |
| One-pair process CPU (median user + sys) | 746.8 ms | 734.3 ms | -1.67% |
| One-pair minor faults (median) | 17,213 | 17,120 | -0.54% |
| One-pair peak RSS (least of three) | 106,972 KiB | 105,720 KiB | below noise floor |

Score ranges: before 249--252, after 253--256. Pinned Zoo QuickJS-NG median
19,840; supplied `ferroscript-main` median 353. The supplied main is a release
build; the agent profile is slower, so main/agent differences cannot be
attributed to this patch. Main's subtracted eval count was 5.418782G. CodeLoad
remains a severe loss to QuickJS; the score improvement is small.

Wasmtime compilation dominates: jQuery quick compilation took roughly
464--474 ms in the paired agent builds versus 35--49 ms in numeric analysis;
Closure compilation took about 34 ms. Instantiation was about 0.1 ms. Parsing
was not isolated. Optimizing allocation traffic here does not establish a
resident-memory win: RSS moves are under 3 MiB, faults barely change, and native
compiler working memory remains. Rust CLI text grew 9,360 bytes (+0.012%).

All five dumped CodeLoad Wasm units have identical non-custom sections before
and after, including code/data; differences are randomized debug label names.
Thus this patch reduces compiler work without changing executable unit bytes.
`FERROSCRIPT_CHECK_ENCODE=1` also passes the dynamic driver.

Raw data: `target/code-load/final-measure/measure.json`, `*-phases-*.stderr`;
drivers: `target/zoo-debug/code-load-once.js`, `target/code-load/code-load-zero.js`.
`target/code-load/measure-final.py` records instructions/cycles/faults, uses
`tools/rss-measure.py`'s spawnrss helper, and interleaves exact Zoo scores with
QuickJS-NG. Discard the earlier `target/code-load/measure.json`: its privileged
counter child could not use user-owned warm caches and rebuilt runtimes.

## Preparation cross-check

The requested main/probe, preparation-counter, and QuickJS comparison tools
were run under the CPU-14 lock. Raw results are `target/code-load/prep-rss.json`,
`prep-counts/results.json`, and `vsq/vs-quickjs.json`. Main and agent optimization
profiles differ; those absolute comparisons are not patch-effect estimates.
Matching-profile preparation comparisons are recorded separately in
`prep-rss-matched.json` and `prep-counts-matched/` (CPU 15, both root/tools
measurement locks held). They show no material effect on preparation:

| Bowser preparation | Before | After |
| --- | ---: | ---: |
| base.js instructions | 1.340091G | 1.339952G |
| TypeScript instructions | 2.202175G | 2.202195G |
| base.js peak RSS / faults | 66,116 KiB / 10,120 | 65,552 KiB / 10,119 |
| TypeScript peak RSS / faults | 87,984 KiB / 17,323 | 87,360 KiB / 17,318 |

Instruction differences are below 0.02%; RSS differences are under 1 MiB.

## Existing findings retained for the next session

Zlib already completes without this session's change. The earlier lane proved
the 90-second report was below its measured 104--116-second runtime, compared
bounded traces with QuickJS through a million loop visits, and landed literal
and i32 round-trip conversion folding (`76ac5d30`). That work reduced fixed
60-cycle execution instructions 183.226G -> 177.196G and measured exact Zoo
zlib scores 1361 -> 1479; QuickJS scored 2192. This session makes no zlib
correctness claim. Prior evidence remains under `target/zoo-debug/measure/`.

The requested tiered-loss report remains unchanged: at threshold 1000, short
Box2D/Gameboy/Mandreel/PdfJS drivers made 109/152/65/72 synchronous native
promotion batches, costing roughly 1122/1620/1573/825 ms in emission plus
Wasmtime/link. Existing `FERROSCRIPT_LAZY_TIER=full` changed single-run exact
scores from 326 -> 2336 (Box2D), 758 -> 3492 (Gameboy), 448 -> 729 (Mandreel),
1129 -> 2909 (MandreelLatency), and 556 -> 3847 (PdfJS). Evidence points to
unoptimized promoted code plus timed promotion pauses. Tier 0 has no OSR, so a
long current invocation stays interpreted. These are previous-session
measurements, not new results; see `target/zoo-debug/measure/tiered-zoo.json`.

Next step: profile Cranelift safepoint/liveness and register allocation on the
jQuery unit. These dominate the remaining per-eval cost. Evaluate changes with
unchanged eager execution policy and separate native quality from compile
latency. Broader tiering-policy changes still require the user's decision.

## Validation and integrator selection

- Existing numeric/int32/bitwise JS selections: 24/24, default + unoptimized,
  with text/binary encode checking on the final source.
- Arithmetic-pair and typed-array element selections: 4/4 across both settings.
- Focused Rust `typed_array_elements_are_read_and_written_unboxed`: 1/1,
  including hinted entries and inlined typed-array arms.
- Test262 `language/expressions/addition` and
  `language/expressions/left-shift`: final unoptimized 184/184; final shipping
  configuration 184/184. Use these directories for lane-check/merge selection.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- No checkpoint gates/full corpora run. Integrator owns those checks.

Risk: compile-time ownership/scratch refactor in a shared numeric pass.
Matching executable bytes and the arithmetic/typed-entry checks limit that
risk. No unit-format change or cache-identity bump is required.
