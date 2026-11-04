# Parallel JavaScript-to-Wasm compilation

Lane `agent/compile-parallel`, based on `07f64d67`, merged with
`test262/trunk` (`e7d136fa`, then `23d458bc`, including the compile-time lane). This changes pass scheduling and ownership
transfer. It does not change the optimization algorithms or the compiler's
numbering rules. The runtime-leftovers follow-up merges trunk `e848ec69`
and preserves its six-slot call path and shared wide adapters. The scaling
measurements below predate that follow-up; its validation is recorded at the end.

## Caller control

`ferroscript::set_compiler_threads(n)` sets the maximum workers **per pass**,
process-wide, independently of Wasmtime's native compiler. Configure it before
starting compiles; concurrent compilations each have this budget. Zero restores
automatic selection. `ferroscript::compiler_threads()` reports that selection.
Without an explicit setter, `FERROSCRIPT_COMPILER_THREADS=N` overrides the
default: the CPU affinity count, capped at four. One bypasses parallel body
transfer completely. Bowser already sets `FERROSCRIPT_COMPILER_THREADS` from its frontend worker
allocation (and sets `RAYON_NUM_THREADS` separately for the native stage), so
updating its Ferroscript dependency uses the budget without an integration
patch. Other embedders can use the setter. No Bowser files are changed here.

Small compiles stay on the existing direct path. Local worker stages require
at least 4,096 module functions and 512 selected functions. Numeric analysis
uses 512 functions for linked units with shared runtime arities, and retains
the 4,096-function threshold for whole-runtime builds. Functions with type
hints keep their existing serial path. Streaming encoding also runs at 4,096 functions when multiple
workers are enabled; the existing 16,384-function serial streaming threshold
is unchanged.

## Ordered barriers and independent work

| Phase | Independent work and remaining dependencies |
| --- | --- |
| Parse | Serial. Boa's scope trees use `Rc`, and the scripts share one interner. Separate parsers would need a deterministic symbol remapping and scope reconciliation step. Splitting one script at text boundaries also needs lexical and early-error context. |
| Lower | Serial. `WasmTranslator` allocates function/label names, data/name offsets, source descriptors, closure metadata and template sites as it traverses the AST. Parallel lowering requires reserving or remapping these identities in source order, beyond pass-driver plumbing. |
| Lexical locals | Analyze each function in parallel, merge the escaped-key set in source order, then rewrite selected functions independently. |
| Binding discovery and environment analysis | Run together per function, reusing body ownership. Parent edges, free-variable/capture fixed points and environment layouts are ordered barriers. Functions that become ineligible only after parent discovery take the existing environment analysis fallback. Binding/environment rewrites still run serially; environment constructors allocate module data. |
| Numeric locals | Existing per-function analysis workers now use exclusive tree transfers. Immutable call arities and struct facts are shared. Helper selection/installation and typed-entry decisions remain ordered; hinted functions keep their existing path. |
| Hoisting, suspension, late passes | Serial. Some scans are local, but callback naming, declaration/constant pools and generated helpers share ordered module state. A separate transfer for each short scan is expensive; these need combined local stages and explicit allocation barriers. |
| Names, sources and tables | Data layout, canonical names, function-source descriptors and sorted code-table numbering remain serial. Scalar-argument analysis and rewriting run per function after signatures are installed in table order. |
| Encode | Resolve the immutable module interface once; resolve and encode private function ASTs in parallel; append code bodies in input order. Declarations, data and final assembly remain serial. The existing text fallback restores input bodies on conversion errors. |

The base already contained opt-in numeric-analysis and streaming-encoding
workers. This lane exposes their budget, makes the default useful, extends
scheduling to the stages above, and removes repeated representation changes.
It does **not** make the entire compiler scale linearly with core count.

## Ownership and memory

`WatModule`, `WatFunction`, ordinary instruction lists and Boa ASTs remain
neither `Send` nor `Sync`. Binding workers build private views containing function/type signatures,
never other functions' bodies, mutable data layout or runtime installations.
Scalar-argument workers need only cursor traversal/replacement, so their views
reuse one function slot and omit every other signature and type. Frozen-function shadows use the same visible signature
as the original module. Results are restored in input order; repeated target
names take the serial fallback.

`ExclusiveInstructions` is a move-only checked boundary. Before transfer it
recursively requires `Rc::get_mut` to succeed for every instruction list
(strong count one, weak count zero). Shared nodes are deep-cloned into private
trees. It exposes no borrowed access, `Clone`, `Deref` or `Sync`. The receiving
worker consumes it to recover ordinary local IR, then checks exclusivity again
before returning a tree. Its sole `unsafe impl Send` relies on this ownership
invariant, not thread-safe reference counts. An exhaustive instruction match
checks every other operand's `Send` bound; adding a variant or a non-Send field
requires updating that boundary. Tests exercise nested strong aliases, weak
handles, every child-list form, shared module owners, frozen shadows, repeated
names, local counters and 1/2/4/8-worker order.

The first implementation used the fully owned instruction enum at every pass
boundary. On the base workload, individual detach/restore walks took roughly
50–100 ms each, and scalar-argument parallelism lost time. Exclusive transfers
preserve strings, vectors and unique list allocations instead. The compact
symbol representation remains appropriate for encoding, where it reduces the
emission copy's operand storage.

There is no persistent pass pool or cache: threads, worker views and job/result
bookkeeping are released at the barrier. Pending jobs contain one module's
existing bodies, not a cloned module per worker. Extra live storage is bounded
by the requested workers' signature views and current function analysis/emission
scratch, plus ordered results. Each worker reserves an 8 MiB stack; mostly
untouched stack reservations are not RSS. Allocator arenas/capacity can outlive
thread exit in the process, so RSS measurements below include them. Fully owned
and compact transfer formats remain available; ordinary serial compiles do not
pay for these worker representations.

`FERROSCRIPT_TIMINGS=1` reports detach, worker and restore times for local
function stages. These are nested wall times, not CPU attribution.

## Measurements

Release builds on the shared Ryzen 9 7950X; CPUs 8–15 for frontend
measurements. Every sample starts a new process and runs `compile --link
runtime`, with a warmed **runtime** cache, fresh source compilation,
`FERROSCRIPT_COMPILER_THREADS=N` and `FERROSCRIPT_TIMINGS=1`. No JavaScript or
Wasmtime native compilation runs in these measurements. This excludes
rebuilding the fixed runtime from an empty cache; it is not a cold-cache
reproduction of the original 13.1-second observation. CPU is user + system
CPU of the process and all its threads (including the small measurement-wrapper
cost), collected with `wait4`; instructions
are `perf stat -e instructions:u`. RSS is the maximum observed per-process
peak, including code, IR, temporary copies, allocator retention and touched
stacks; it excludes unmapped stack reservations and filesystem page cache.

`base` is the exact newline-separated concatenation of `dom-shim.js`,
`base.js` and `bench/workloads/page-youtube-base/bench.js`. The other three
inputs use `scripts/bench.py`'s `assemble(workload, 1, fetch_workload(workload))`,
including its normal prelude, wrappers and driver. Input sizes and SHA-256s,
every sample, ranges, instruction counts, artifact hashes and gate
comparisons are in [compile-parallel-measurements.json](compile-parallel-measurements.json).

The table below is the **final combined branch**, after the required
compile-time merge: two paired rounds, median wall/CPU/instructions and the
maximum of the two RSS peaks. Thread order rotates between workloads/rounds.
The five-round isolated threading measurements remain in the JSON. Host load
changed substantially during those earlier rounds; neither the overall
median nor a single fast run proves linear scaling.

| Workload | Threads | Wall s | CPU s | Peak MiB | Instructions G |
| --- | ---: | ---: | ---: | ---: | ---: |
| page-youtube-base | 1 | 8.65 | 8.73 | 842 | 56.472 |
| page-youtube-base | 2 | 8.00 | 9.62 | 908 | 57.893 |
| page-youtube-base | 4 | 6.73 | 9.02 | 925 | 58.285 |
| page-youtube-base | 8 | 7.30 | 10.40 | 934 | 59.074 |
| page-youtube-all | 1 | 8.91 | 8.93 | 890 | 57.819 |
| page-youtube-all | 2 | 7.82 | 9.46 | 942 | 59.283 |
| page-youtube-all | 4 | 7.38 | 9.65 | 973 | 59.684 |
| page-youtube-all | 8 | 7.19 | 10.18 | 980 | 60.500 |
| octane-mandreel | 1 | 12.85 | 13.23 | 1379 | 103.073 |
| octane-mandreel | 2 | 12.05 | 13.40 | 1143 | 105.215 |
| octane-mandreel | 4 | 11.78 | 13.69 | 1153 | 105.316 |
| octane-mandreel | 8 | 10.95 | 13.12 | 1179 | 105.271 |
| tooling-typescript-transpile | 1 | 9.04 | 9.02 | 984 | 58.533 |
| tooling-typescript-transpile | 2 | 8.22 | 9.69 | 1045 | 60.423 |
| tooling-typescript-transpile | 4 | 7.79 | 9.99 | 1084 | 60.931 |
| tooling-typescript-transpile | 8 | 7.39 | 10.31 | 1097 | 61.994 |

Four threads are the default because eight gave no consistent benefit on
Mandreel or TypeScript, while increasing total work and retained allocator
capacity in earlier rounds. At four threads versus one, final median wall
time improves 22% (base), 17% (all page scripts), 8% (Mandreel) and 14%
(TypeScript). Base peak RSS rises from 842 to 925 MiB; TypeScript from
984 to 1,084 MiB. Mandreel's
peaks vary markedly between repetitions; its apparent reduction is not
evidence that adding threads inherently saves resident memory.

### Attribution and serial overhead

Before the second trunk merge, five paired rounds against the supplied
`07f64d67` release binary measured **0.4–0.5% fewer one-thread instructions**
for all four workloads: no measured serial instruction penalty. Binding and
environment analysis share a body visit, and the one-thread path skips worker
views and ownership checks. The later 512-function eligibility change only
affects medium linked units; Mandreel received a complete five-round rerun.
The resolved-key guard received final artifact/instruction rechecks at every
requested thread count. Those measurement epochs are explicit in the JSON.

The final combined one-thread instruction reductions also include the other
lane's hashing, borrowing traversal and numeric-analysis fixes; they must not
be credited to parallel scheduling. On the final base workload, numeric
analysis and encoding scale, while parsing, lowering, global capture/layout
work and names/tables leave a substantial serial floor.

The same final base runs, by phase (nested wall times; two-run medians):

| Base phase | 1 thread ms | 4 threads ms | 8 threads ms |
| --- | ---: | ---: | ---: |
| parse | 684 | 572 | 600 |
| lower | 557 | 525 | 556 |
| lexical locals and bindings | 935 | 826 | 838 |
| numeric locals | 1606 | 618 | 505 |
| names, sources, tables | 1024 | 1013 | 1143 |
| scalar call arguments | 209 | 210 | 217 |
| encode | 1340 | 841 | 962 |

Names/tables include the scalar-argument row; do not sum those two rows.
Lexical/binding and scalar-argument timings include worker setup and ordered
merges, so their whole duration is not independently parallel. Numeric and
encoding work show the largest reductions; these numbers do not imply that
parse/lower were parallelized.

### Largest function and remaining work

A standalone JAWSM lowering-only probe of Mandreel found **1,514 functions**
and **4,513,752 instructions**: `global_init-1` holds **2,756,054 (61.1%)**.
This is an instruction distribution, not CPU attribution, and excludes
Ferroscript's prelude and optimization passes. The old 4,096-function gate
therefore missed a large unit. The new gate enables its independent work,
but the large initializer still limits per-function scheduling. Its existing
late outlining creates more than 1,400 chunks only **after** numeric analysis,
which helps encoding but cannot parallelize that earlier analysis. Moving
outlining earlier changes emitted code; preserving serial bytes needs
pass-internal block summaries and a deterministic fixed-point merge instead.
That is algorithmic work, beyond this pass-driver lane.

Binding worker views currently copy all visible signatures per worker and
per stage: O(workers × module signatures), even though most functions call
only a small subset. Profiling after the compile-time merge showed the
scalar-argument phase lost time to that setup, so its workers now reuse a
single function slot; they never build the signature/type view. This explains some extra instructions/RSS at higher counts.
The next shared-state improvement is an immutable, Send signature/arity
interface for cursors and rewriters, rather than a private full signature
module per worker. Keep module data allocation and ID assignment behind
ordered barriers. The timings do not support adding a separate transfer for
every short scan; combine compatible local passes before dispatch instead.

Parse and lowering remain serial for the reasons in the phase table. The
whole pipeline does **not** use every core continuously or scale eightfold.
This lane makes the independent stages use the caller's budget and measures
the remaining limits. No Wasm format or cache key needs a thread-count field:
thread count does not change the emitted bytes.

## Validation

- The complete requested `--lib`, `js_regressions`, `pipeline`, `retained`,
  `buffers`, `modules`, `cli`, `benchmark` gate runs with
  `FERROSCRIPT_JS_VARIANTS=default,unoptimized` after each final merge.
- Both Test262 stratified samples run through `agent-test262.sh`, once with
  `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` and once without it.
- Isolated-lane modules are byte-identical to the supplied serial reference
  in 128 checks, across processes and 1/2/4/8 threads. After the compile-time
  merge, all 24 parallel modules equal their **same-revision serial** modules.
  TypeScript differs from the old base because that lane now splits large
  arrow bodies; the other three inputs remain equal to the old base too.
- The requested release Zoo gate is run on CPUs 18,19 with one score
  repetition, against `target-release/release/ferroscript`. A second control
  sets `FERROSCRIPT_GC=copying` in both binaries and applies the stricter 5%
  score / 15% compile limits from `AGENTS.md`. The required merge changes
  the default collector from copying to generational; comparing defaults
  therefore also compares collector policy. Earlier wall-score failures and
  retries are load-sensitive and are not frontend speed evidence.
- `python3 scripts/agents.py check --path .` and `git diff --check` pass.

The source tested for the scaling-table handoff was `029f7ae9`. The full selected test gate passes
(255 library tests passed, 14 ignored; all 560 JavaScript regression variants
and every selected integration target passed). Each Test262 sample passes **559/559** variants. The final requested
Zoo comparison passes all configured checks: output sizes are unchanged and
compile CPU time improves by at least 11.3%. Its worst default-collector score
is Splay at -8.77%, within the script's configured identical-output allowance;
this is not a pass under an unconditional 5% score rule. The same-copying-GC
control passes the explicit 5% score rule (worst -4.28%) and 15% compile rule.
An additional three-repetition comparison with both default collectors and
explicit 5% score / 15% compile budgets **fails**: Splay is -19.19%; every
other metric passes. That historical comparison did not clear an unconditional
5% default-collector score rule. This comparison includes the required
trunk merge's collector change; the same-copying control isolates that
configuration difference but does not waive the default-rule failure.
The integrator subsequently confirmed the Splay difference came from the
pre-generational reference, not this lane, and requested that the merge queue
measure against current trunk. No Zoo rerun accompanies the follow-up merge. The raw comparisons and commands are in the JSON. The shipping sample is recorded with
`test262-progress.py record`: [shipping sample](../tests/test262-progress/3d1b7a0d9233a865012703a30a921080079ecd9d709f204785e41e3846c81c8c.json).

Native `.text` grows 1.42% (48,800,432 to 49,495,472 bytes); the executable
grows 1.04%. These totals include both merged lanes, not just threading.
The native compiler's ELF section sizes are recorded separately from Wasm
output sizes and frontend RSS in the JSON; the final comparison includes
both required trunk merges.


## Commits for integration

- `3db70561`: public worker-budget API, bounded ordered scheduling, and
  detached per-function views.
- `36350751`: lexical/binding/environment and scalar-argument stages;
  multi-worker streaming-encode selection.
- `89038d4e`: checked exclusive transfers, exhaustive Send checks, ownership
  regressions, and pass-boundary timing.
- `1ebeb8c9`: enable numeric workers for linked units with 512–4,095 functions.
- `dba6b75f`: detect aliases by resolved function key before detachment.
- `5f30a407` and `5e2b9e5c`: required trunk merges, through `23d458bc`.
- `d903b99c`: preserve the merged `Locals` map/hasher in transferred headers.
- `029f7ae9`: one-function scalar worker views, restoration by original key,
  and leading-dollar symbol coverage.

No pushes, stash operations, protected gate edits or changes to other
worktrees were made. Release targets are private to this worktree; build and
measurement outputs are deliberately untracked.

## Runtime-leftovers integration follow-up

Merge `c87222c9` incorporates trunk `e848ec69`. Both scalar proof stages still
use the one-function worker views. The merged `reads` width parameter is
passed explicitly as four for those stages; rewriting completes before the
six-slot wide-call pass runs. Trunk's six-slot path and shared wide adapters
are retained unchanged. No additional worker views, body copies or retained
queues were introduced by the conflict resolution.

The complete requested merge-gate selection passes on this source: **570 JS
variants**, **255 library tests** (14 ignored), and every selected integration
target. The Test262 sample passes **559/559** variants in both configurations;
[shipping record](../tests/test262-progress/fb1d655b7d4f5cfeb013ff0f258129494f976418fb40cd140f5b2dfb6ca4ba4e.json). Base.js and TypeScript transpile each emit
identical bytes at **1 and 4 threads**; the four-thread timing logs confirm
that the scalar workers actually ran. Digests and report paths are in the
JSON's `integrator_merge` entry. `agents.py check` and `git diff --check` pass.
Zoo and the scaling matrix were skipped at the integrator's request.
