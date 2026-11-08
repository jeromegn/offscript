# Large-program Zoo tiering: report only

This study changes no tiering policy. The historical losses in the brief
(Box2D 0.39, Gameboy 0.48, MandreelLatency 0.48, PdfJS 0.79 times QuickJS)
were recorded before the current background tier-up implementation. Current
paired release scores are recorded in [zoo-perf.md](zoo-perf.md); those old
ratios must not be presented as measurements of this build.

## Paired release scores

Same release binary with `--tiered` off/on, CPU 14 and both measurement locks,
one compiler/Rayon thread, three interleaved repetitions with Zoo's exact
QuickJS-NG. Each runtime configuration was primed untimed. Host is shared;
these score medians retain substantial wall-time variability.

| Score | Native default | Tiered | Tiered/default | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 228 | 2348 | 10.298 | 14747 |
| Box2D | 5326 | 3069 | 0.576 | 4865 |
| Gameboy | 7388 | 4188 | 0.567 | 7994 |
| Mandreel | 645 | 766 | 1.188 | 894 |
| MandreelLatency | 4854 | 2677 | 0.552 | 5343 |
| PdfJS | 6402 | 3942 | 0.616 | 4958 |

Current tiering helps CodeLoad by avoiding much native compilation, while
losing throughput or latency on these larger execution-heavy programs. The
historical 0.39–0.79 ratios have changed; they cannot be used unchanged as the
rationale for an implementation change today. Mandreel throughput improves in
this pairing even while its latency score worsens.

## What still costs work

The ordinary CLI compiles native code before execution. `--tiered` starts
supported bodies in tier 0, with a default heat threshold of 1,000 and
one-function preparation batches. Opcode dispatch and dynamic value handling
remain on the execution path until a subsequent call uses installed native
code. Cold bodies can finish all their useful work without promotion.

Back-edges increment heat but **do not request compilation or replace the
active frame**. The next function entry can request promotion. Managed workers
compile with full optimization, while the guest continues interpreting; safe
host crossings poll and install completed code. Pending entries periodically
poll with the existing 256-entry threshold. Already active interpreter frames
keep their original bytecode. Long loops, one-shot initialization and bodies
that are rarely reentered therefore cannot use native code during that
invocation. This behavior is explicit in `fs_tier0_backedge` and the worker
publication protocol; it is not the older synchronous quick-tier mechanism.
See [tier0-background-tierup.md](tier0-background-tierup.md).

Workers also consume CPU for parsing/lowering, passes, native compilation and
link publication. On a one-CPU benchmark they compete with the guest. The
native-lazy CodeLoad trace separately demonstrates repeated small-module costs:
45 first-call batches, with 253 ms translation and 222 ms native compilation
under verbose instrumentation. Those totals are not attributed to the four
large programs, but explain why promotion can affect latency as well as
throughput. MandreelLatency is particularly sensitive to work during a frame.

## Actual materialization in this build

Release CLI built from `06762ea7`, one compiler/Rayon thread, CPU 26, runtime
primed before tracing. `FERROSCRIPT_TIER_STATS=1`, `FERROSCRIPT_LAZY_STATS=1`
and `FERROSCRIPT_LOAD_CPU=1` were used only for diagnostics; these unquiet
traces are excluded from the score comparison.

| Program | Prepared bytecode bodies | Header/bytecode bytes | Native batches | Unique native source spans |
| --- | ---: | ---: | ---: | ---: |
| Box2D | 920 | 90,740 | 39 | 167 |
| Gameboy | 955 across two namespaces | 77,093 | 54 | 156 |
| Mandreel | 1,505 | 5,434,225 | 35 | 68 |
| PdfJS | 976 | 1,630,419 | 33 | 80 |

The materialized batch source set is much smaller than the prepared bytecode set. These
counts are **not percentages of hot execution**: some bytecode never executes,
and a source span can emit multiple native helpers. Initially eager unsupported
forms are outside these batch counts. They establish that these
runs do not simply end up with all code eagerly native. All four runs finish.
Of the native jobs, 1/1/2/0 respectively complete after the top-level script
returns; most compile before that boundary. Thus waiting for all compilation
only at the end of a turn is not the principal remaining limitation. The
active-frame and next-entry restrictions persist during the turn.

The trace alone does not assign an exact instruction share to individual
interpreter bodies. PerfMap writes `/tmp` in this Wasmtime version, so it was
not enabled under this lane's worktree-only scratch rule. Source-level policy
and materialization counts support the mechanisms above; the paired score
comparison establishes their aggregate outcome. Further attribution should
capture guest function addresses through `Module::functions()` into a file
inside the worktree before considering OSR or a new promotion policy.

Raw evidence: `target/zoo-release/tier-*.{stdout,stderr}`,
`tier-summary.json` and `tier-study/`. No default change is proposed from these
noisy scores. Lowering the threshold trades interpreter work for more compiler
work and retained native code; changing that balance or enabling interpretation
by default remains a user decision.
