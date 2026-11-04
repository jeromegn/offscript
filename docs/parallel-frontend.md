# Ordered parallel parsing and cheaper front-end barriers

Lane `agent/parallel-frontend`, based on `7ef9b3a1`.

This is a **partial implementation of the requested front-end parallelism**.
Complete independent classic scripts can parse and analyze scopes concurrently.
Single-script parsing and JavaScript-to-IR lowering remain serial. Two lowering
worker prototypes were measured and rejected because they increased both
lowering work and wall time. The branch also removes recurring allocations,
copies and text lookups from lowering and the ordered numbering barriers.
It does not introduce a front-end cache or change Wasmtime/Cranelift.

## Changes and ownership

* `4942d3ec`: Linux process CPU time in `FERROSCRIPT_TIMINGS`, alongside wall
  time and RSS. It sums all process threads; use it for isolated compilations,
  as with the existing process RSS reporting. Disabled reports do not read a
  CPU clock. In-memory `timings::capture` retains its existing wall-time API.
* `2231c616`: separate Boa's existing complete-script syntax and scope stages;
  parse complete sources on bounded workers, merge their interners in source
  order, remap every AST symbol, then analyze independent scope graphs on
  workers against the final immutable interner. Backend and linked page-unit
  compilation use the same path. `frontend_probe` compiles prepared script
  lists without executing guest code or compiling native Wasm.
* `38246c65` and `1c026fe0`: reuse a function's eval scan and lexical-name set;
  release the latter before descending into nested functions. Copy interned
  UTF-16 directly into owned module data, without the intermediate vector and
  repeated symbol-map lookup. Add the JavaScript identity/reflection regression.
* `b771bf58`: use canonical `Name` keys in code-table discovery and lookup;
  sort the referenced-name snapshot once before assigning indices. Replace
  one-for-one cursor edits in code-table and source-descriptor rewriting with
  borrowed-slice walks, including block, loop, if and every try/catch arm.
  Construct name/index tables from borrowed data; keep a count through later
  passes instead of copying and retaining every name's bytes. Layout recording
  accepts that borrowed iterator too.
* `ebc01313`: avoid parser workers below 128 KiB or when one source exceeds
  75% of the page's source bytes. Bytes are a cheap scheduling estimate, not
  a JavaScript boundary detector. A single bundle cannot benefit from parsing
  neighboring tiny scripts on other cores.
* `1ebaed35`: move the first parser's interner into the coordinator; it already
  has exactly the serial numbering. Skip AST remapping when the remaining
  symbol map is the identity.
* `71130f9b`: preserve the standard compiler's **16 MiB** recursion budget on
  parser workers. Existing local IR workers retain their 8 MiB reservation.
  The prior 8 MiB parser prototype aborted on valid 800/1,000-parenthesis
  inputs that the serial compiler accepted; the regression and release probe
  now pass and emit the same bytes as the base.

The existing `set_compiler_threads` / `FERROSCRIPT_COMPILER_THREADS` budget
controls these workers as well as the pass driver. One keeps the direct path,
without worker interners, symbol maps or AST transport. Threads and queues end
at each barrier; there is no persistent parser pool or retained request state.

`Interner` can safely be Send + Sync: its raw pointers refer only to its own
stable heap buffers or immutable statics, its public resolutions return borrowed
slices, and mutation requires `&mut Interner`. It has no reference counts,
interior mutation or thread-local backing storage. This is distinct from Boa's
AST, whose scopes and binding strings still have non-atomic reference counts.

A private, move-only `ParsedScript` is the AST transfer boundary. Its only
producer starts a fresh parse, accepting no external scope, AST or interner.
All non-static aliases are inside its graph; parser temporaries are destroyed
before transport. Scope analysis also starts from a fresh private global scope.
The packet exposes no Clone, Sync or borrowed accessor. No ordinary AST or
scope type acquires Send/Sync. Changes to the parser's graph ownership or its
non-Send field types require auditing this boundary.

Scope analysis must follow symbol merging. Boa iterates symbol-keyed binding
sets, so analyzing under private symbol numbers and merely remapping syntax
can change binding-vector/slot order. The tests compare analyzed ASTs, including
100 var bindings and captured locals, not just printed syntax. They also cover
Unicode, lone UTF-16 surrogates, labels, patterns, private names, regex flags,
raw/cooked templates, inferred names, directive boundaries and source-ordered
errors. Syntax errors stay in their source slots until scope validation has
completed, preserving an earlier scope error ahead of a later syntax error.

Final strings, generated names, functions, labels, types, template/regexp/new
sites, descriptors and data placement still belong to the serial lowerer.
Neither a hash value nor a worker's completion order assigns an emitted index.
The borrowed numbering walks preserve the existing general validation/error
paths and symbolic independent-unit operands. No layout format, runtime ABI,
compiler-thread cache key, or guest allocation behavior changes.

## Measurement method

The compact receipt is
[benchmarks/parallel-frontend-2026-11-04.json](benchmarks/parallel-frontend-2026-11-04.json).
It records binary/input hashes, every measured row and phase, repeats, identity
checks, layout controls, discarded experiments and gate results. Large source,
Wasm, layout, compiler-cache and raw log files remain under
`target/frontend-measure/` and are deliberately untracked.

Release CLIs were built with `scripts/cargo.sh build --release` in separate
`target/release-base` and `target/release-candidate` directories inside this
worktree. The reference source was also archived inside this worktree. Its
CPU-reporting build in `target/release-base-instrumented` changes only the
production timing reporter and the rustix time feature; it emits identical
Wasm. Serial instruction controls use the original, uninstrumented base.
Agent test builds and Test262 runs use the required wrappers and host slots.

Measurements start fresh processes with warmed runtime caches and fresh source
compilation, pin to CPUs 8–15, and use `compile --link runtime`. They execute no
JavaScript and perform no Wasmtime native compilation. `perf stat` counts user
instructions across all threads; GNU time records total process CPU and RSS.
The phase reporter adds process CPU attribution and nested wall/RSS values.
Overall peaks include compiler code, live AST/IR, temporary copies, touched
stacks and allocator capacity. Reserved, untouched stack address space is not
RSS. This is not a measurement of native compilation or guest heap residency.

The four combined inputs match the previous lane: `base` is the exact
newline-separated dom-shim/base.js/page-youtube-base driver; the other inputs
use `bench.py`'s ordinary assembly at one iteration. The combined all-page input
is one Script. A second matrix uses the prepared complete classic-script parts
and the page API, preserving their boundaries. The balanced case is a synthetic
page containing four identical complete base inputs, an intentionally favorable
case for independent-script parsing, not a claim about typical pages.

Main results use two interleaved before/after rounds with rotating thread order;
serial controls disable all telemetry. Page results use one paired round at
1/2/4/8, with additional four-worker balanced-page repeats. The host is shared.
Instruction counts are primary; CPU/wall ranges are observations, not evidence
of a quiet host or linear scaling. Nested phase rows must not be summed with
their parents. Sampling `perf record` was unavailable under this host's PMU
permissions; a separate Callgrind run supplied allocation/traversal attribution.

## Combined-input totals

Each cell is base → candidate; seconds, MiB and billions of instructions.

| Workload | Workers | Wall s | CPU s | Peak MiB | Instructions G |
| --- | --- | --- | --- | --- | --- |
| base | 1 | 7.29 → 6.66 | 7.11 → 6.68 | 576 → 562 | 53.199 → 52.454 |
| base | 2 | 6.62 → 6.42 | 8.03 → 7.63 | 624 → 616 | 54.315 → 53.696 |
| base | 4 | 6.23 → 6.47 | 8.13 → 8.32 | 642 → 631 | 54.559 → 53.908 |
| base | 8 | 6.00 → 6.29 | 9.94 → 9.70 | 664 → 655 | 55.009 → 54.259 |
| page-youtube-all | 1 | 6.28 → 6.37 | 6.36 → 6.45 | 594 → 591 | 54.637 → 54.002 |
| page-youtube-all | 2 | 6.75 → 6.60 | 7.84 → 7.69 | 632 → 637 | 56.003 → 55.130 |
| page-youtube-all | 4 | 5.53 → 6.39 | 7.93 → 8.73 | 648 → 658 | 56.069 → 55.295 |
| page-youtube-all | 8 | 5.41 → 5.63 | 9.91 → 10.30 | 699 → 699 | 56.497 → 55.742 |
| octane-mandreel | 1 | 9.42 → 9.32 | 9.66 → 9.53 | 1079 → 1067 | 90.034 → 88.990 |
| octane-mandreel | 2 | 9.44 → 9.12 | 10.17 → 9.80 | 1108 → 1097 | 90.451 → 88.968 |
| octane-mandreel | 4 | 9.35 → 9.37 | 10.59 → 10.62 | 1081 → 1082 | 90.642 → 89.044 |
| octane-mandreel | 8 | 9.04 → 8.91 | 11.49 → 11.50 | 1098 → 1090 | 89.983 → 89.208 |
| tooling-typescript-transpile | 1 | 6.71 → 6.76 | 6.80 → 6.80 | 672 → 668 | 56.368 → 55.613 |
| tooling-typescript-transpile | 2 | 6.30 → 6.12 | 7.49 → 7.29 | 720 → 713 | 57.800 → 57.026 |
| tooling-typescript-transpile | 4 | 5.79 → 5.80 | 7.72 → 7.81 | 745 → 751 | 58.071 → 57.244 |
| tooling-typescript-transpile | 8 | 5.89 → 6.07 | 9.13 → 9.98 | 803 → 791 | 58.640 → 57.907 |


## Phase wall and CPU

Each cell is **wall/CPU milliseconds, base → candidate**. `passes` includes the lexical/numeric/local pipelines; the full receipt retains every nested phase, RSS and range. The CLI validation phase is included in process totals but is not native compilation.

### base

| Workers | Parse | Lower | Passes | Names/sources/tables | Encode |
| --- | --- | --- | --- | --- | --- |
| 1 | 685/654 → 545/542 | 561/535 → 406/404 | 3284/3157 → 2896/2896 | 798/791 → 803/785 | 778/780 → 872/877 |
| 2 | 658/650 → 686/665 | 501/496 → 466/461 | 2728/3785 → 2586/3583 | 852/920 → 766/838 | 718/941 → 712/899 |
| 4 | 767/619 → 679/596 | 430/428 → 620/500 | 2459/4077 → 2498/4192 | 894/982 → 805/894 | 639/898 → 544/899 |
| 8 | 674/631 → 613/603 | 500/497 → 440/433 | 2297/5666 → 2633/5641 | 813/972 → 899/914 | 518/948 → 601/945 |

### page-youtube-all

| Workers | Parse | Lower | Passes | Names/sources/tables | Encode |
| --- | --- | --- | --- | --- | --- |
| 1 | 575/571 → 568/565 | 450/448 → 430/428 | 2770/2789 → 2782/2801 | 729/727 → 730/726 | 759/764 → 799/802 |
| 2 | 695/634 → 612/606 | 452/449 → 481/477 | 2665/3624 → 2808/3681 | 1011/1018 → 830/884 | 811/966 → 686/869 |
| 4 | 588/584 → 599/594 | 456/453 → 582/528 | 2106/3983 → 2754/4611 | 790/908 → 795/915 | 536/868 → 563/900 |
| 8 | 584/581 → 616/603 | 444/443 → 518/485 | 2060/5908 → 2265/6334 | 737/897 → 714/875 | 526/943 → 460/870 |

### octane-mandreel

| Workers | Parse | Lower | Passes | Names/sources/tables | Encode |
| --- | --- | --- | --- | --- | --- |
| 1 | 671/669 → 678/676 | 501/499 → 512/509 | 4254/4307 → 4268/4313 | 766/783 → 702/716 | 918/948 → 902/924 |
| 2 | 690/687 → 674/671 | 528/528 → 508/506 | 4173/4692 → 3946/4427 | 859/896 → 783/820 | 927/959 → 964/999 |
| 4 | 690/687 → 683/679 | 515/514 → 525/519 | 3954/4979 → 4117/5169 | 870/915 → 816/864 | 955/989 → 911/949 |
| 8 | 664/663 → 672/671 | 522/520 → 520/518 | 3791/6021 → 3802/6159 | 847/898 → 790/835 | 948/976 → 902/936 |

### tooling-typescript-transpile

| Workers | Parse | Lower | Passes | Names/sources/tables | Encode |
| --- | --- | --- | --- | --- | --- |
| 1 | 946/942 → 956/937 | 477/476 → 491/483 | 2574/2605 → 2631/2645 | 833/833 → 758/758 | 797/798 → 797/798 |
| 2 | 903/900 → 925/921 | 476/476 → 467/467 | 2329/3143 → 2282/3093 | 877/958 → 780/855 | 617/828 → 615/819 |
| 4 | 919/914 → 927/921 | 472/472 → 468/467 | 1976/3380 → 2002/3478 | 826/949 → 770/900 | 508/838 → 514/845 |
| 8 | 941/936 → 937/933 | 471/472 → 482/482 | 1944/4508 → 2116/5346 | 869/1045 → 830/1007 | 480/918 → 491/920 |


On the direct one-worker path, separating the unchanged Boa algorithms shows that syntax/lexing dominates parsing; scope analysis is the smaller part.

| Workload | Syntax CPU ms | Scope CPU ms | Scope share |
| --- | --- | --- | --- |
| base | 469.9 | 71.2 | 13.2% |
| page-youtube-all | 488.6 | 75.7 | 13.4% |
| octane-mandreel | 605.0 | 70.2 | 10.4% |
| tooling-typescript-transpile | 756.9 | 179.3 | 19.2% |


## Complete-script page API

The real page parts contain one dominant script in base (99.56%), Mandreel (99.68%) and TypeScript (99.48%); they keep direct parsing. YouTube all is 72.68% base.js and qualifies for workers. The byte-size guard is an estimate; its escaped inline-data text is cheaper per byte than the player AST, so the real-page result is much smaller than the balanced case.

| Workload | Workers | Parse wall/CPU ms | Whole wall s | Whole peak MiB |
| --- | --- | --- | --- | --- |
| base | 1 | 592/589 → 637/631 | 7.59 → 7.73 | 470 → 468 |
| base | 2 | 633/630 → 609/604 | 6.88 → 6.64 | 629 → 634 |
| base | 4 | 592/589 → 584/581 | 6.23 → 6.09 | 636 → 634 |
| base | 8 | 610/607 → 620/615 | 6.06 → 6.16 | 656 → 652 |
| page-youtube-all | 1 | 649/644 → 623/617 | 7.74 → 7.59 | 505 → 511 |
| page-youtube-all | 2 | 636/631 → 616/630 | 6.87 → 6.94 | 659 → 716 |
| page-youtube-all | 4 | 631/626 → 625/644 | 6.29 → 6.24 | 661 → 817 |
| page-youtube-all | 8 | 631/626 → 641/662 | 6.39 → 6.31 | 682 → 814 |
| octane-mandreel | 1 | 687/683 → 676/670 | 13.16 → 12.65 | 1245 → 1247 |
| octane-mandreel | 2 | 681/675 → 667/663 | 11.40 → 11.24 | 1558 → 1557 |
| octane-mandreel | 4 | 694/691 → 678/674 | 11.39 → 11.45 | 1560 → 1556 |
| octane-mandreel | 8 | 682/679 → 717/711 | 11.97 → 11.94 | 1555 → 1555 |
| tooling-typescript-transpile | 1 | 1034/1028 → 1086/1077 | 8.39 → 8.49 | 555 → 554 |
| tooling-typescript-transpile | 2 | 1021/1014 → 1032/1026 | 8.33 → 7.82 | 769 → 760 |
| tooling-typescript-transpile | 4 | 1018/1012 → 1080/1069 | 7.44 → 7.36 | 799 → 798 |
| tooling-typescript-transpile | 8 | 1064/1057 → 998/993 | 7.70 → 7.28 | 847 → 852 |
| balanced-four-base | 1 | 2347/2335 → 2311/2299 | 32.98 → 31.10 | 1680 → 1681 |
| balanced-four-base | 2 | 2195/2185 → 1199/2360 | 27.91 → 26.56 | 2316 → 2250 |
| balanced-four-base | 4 | 2254/2245 → 709/2762 | 27.23 → 25.89 | 2311 → 2246 |
| balanced-four-base | 8 | 2371/2347 → 990/3619 | 26.96 → 25.71 | 2339 → 2414 |

Across three four-worker pairs, balanced-page parse wall medians fall from
2.254 s to 0.709 s (3.18×). Parse CPU rises from 2.245 s to 2.762 s (+23%),
and the maximum process peak observed at the parse barrier rises from 561 MiB
to 864 MiB. These are process measurements at that phase, not AST-only memory.
The real workloads do not establish a consistent whole-compile speedup.


## Cost and remaining work

The one-thread changes remove work rather than dispatching it. The largest
ordinary savings come from constant-time canonical-name membership, sorting
only once, and avoiding cursor frames, temporary child-list vectors, Rc clones
and replacement vectors for one-for-one edits. The data/index builder no longer
copies the entire UTF-16 name list through the later passes. These reductions
do not establish lower resident memory: the RSS tables include both increases
and decreases, with allocator/runtime variation of similar magnitude.

Parallel parsing adds private parser interners and scratch, a merged symbol
namespace, one temporary dense symbol map at a time, job/result bookkeeping,
worker stacks and allocator arenas. Each AST exists once. Moving the first
interner avoids its full string copy, and identity maps avoid another AST walk.
All extra logical storage is bounded by one page and its worker budget, but
allocator capacity can outlive thread exit. The balanced parse-stage RSS cost
is material and is reported alongside the speedup. No claim is made that fewer
allocations alone reduce RSS. The fixed guest runtime and its memory/code are
byte-identical.

Telemetry-disabled one-worker instruction controls establish the serial cost relative to the exact base:

| Workload | Base G | Candidate G | Change |
| --- | --- | --- | --- |
| base | 53.435 | 52.449 | -1.85% |
| page-youtube-all | 54.892 | 53.879 | -1.85% |
| octane-mandreel | 90.097 | 88.753 | -1.49% |
| tooling-typescript-transpile | 56.724 | 55.660 | -1.88% |

The compiler ELF `.text` is 49,708,528 → 49,672,816 bytes. The minimal Wasm remains 965,198 bytes; all seven Zoo/minimal outputs are byte-identical.


Per-function lowering is **unfinished**. The lowerer couples IR emission to
first-use string/name allocation, private lexical-key encoding, generated
function names, class/constructor context, template/regexp/new-site globals,
raw literal data with embedded addresses, and postorder source descriptors.
Scope trees also cannot simply be borrowed or cloned across threads: cloning
an Rc handle is not an ownership transfer, and scope lookup has a lazy mutable
binding index.

A measured prototype lowered ordinary leaf functions with simple parameters
and a restricted syntax whitelist. Workers owned cloned scope-free syntax,
used private translators and typed symbolic data operands, and returned
exclusive IR trees. The coordinator replayed data allocations in source order,
relocated only typed operands (never arbitrary numeric constants), and restored
real function/source numbering. All four workload outputs and the 1/2/4/8-worker
synthetic identity test matched. Nevertheless the subset covered only 2,056
base functions, 2,254 all-page functions, 3,556 TypeScript functions and 814
Mandreel functions; the large initializers remained serial. Preparation,
private state, symbolic operands, transfer checks and ordered replay outweighed
the independent work. The prototype is not shipped, including its experimental
environment variable or unsafe AST-subset transport.

Two paired release runs at four workers, leaf prototype disabled → enabled (lowering includes preparation and ordered merge):

| Workload | Lower wall ms | Lower CPU ms |
| --- | --- | --- |
| base | 377.0 → 394.0 | 375.9 → 429.8 |
| page-youtube-all | 377.5 → 403.0 | 375.6 → 442.2 |
| octane-mandreel | 459.5 → 536.8 | 457.6 → 558.8 |
| tooling-typescript-transpile | 445.2 → 488.5 | 444.4 → 559.5 |


A prior function-fact worker prototype added 39–49 ms of CPU to base.js, and
parallelizing the short code-table rewrite paid more for detachment than it
saved. Those were removed too. The retained borrowed walks are the cheaper
solution for that barrier.

A broader lowering design needs immutable lexical/context metadata and typed
allocation handles/relocations for every dependent representation, followed by
an explicitly source-ordered allocation/numbering plan. Raw `i32.const` values
cannot safely be remapped by numeric range: JavaScript integers, tagged lexical
keys and addresses overlap. Encoded literal payloads need explicit relocations
as well. Source text/offset metadata should be shared immutably rather than
copied per function. The rejected subset's work and RSS measurements support
addressing that representation boundary before adding more workers.

Single-script body parsing is not split here. Whole-script grammar/early-error
context includes lexer goals, directive strictness, await/yield, private names,
labels and surrounding scopes. A textual function-boundary scan does not supply
that context. A sound parallel body parser needs parser-supported deferred body
nodes/context and reconciled early-error/scope analysis; no sound and faster
version was established in this lane. This remains a limit on the original goal.

## Correctness and gates

The final core (`71130f9b`) passes the exact requested `FERROSCRIPT_JS_VARIANTS=default,unoptimized` selection: **281 library tests** (15 intentionally ignored), **584 JS variants**, pipeline 9, retained 6, buffers 5, modules 20, CLI 12 and benchmark 4. Both stratified Test262 samples pass **559/559** variants. The four shipping language directories cover **10,515 variants in 5,492 files**: **10,485 pass**, 28 retain their runtime failures and 2 remain unsupported. Every per-variant status equals the base: **zero regressions and zero status changes**. This is not a claim that those directories are entirely conformant.

The requested release Zoo gate uses CPUs 18,19 and one score repetition. It passes; its worst score is -4.62%, largest compile CPU growth +6.10%, largest compile-instruction change -1.47% and output growth zero. These measurements also satisfy the binding 5% score / 15% compile / 2% size limits. String-append scaling is 3.99942. No runtime speedup is claimed from identical Wasm.

All combined-input artifacts match the exact base and their same-revision serial artifacts at 1/2/4/8 workers. The page API does too, including the balanced repeats. Ten additional minimal/Zoo/regression sources match across base/candidate and 1/4 workers (40 checks). All four pages' fresh layout units match the base; units following the base's layout match base-follow and candidate-follow at 1/4 workers. The serialized record hashes are retained in the receipt. The 800/1,000-depth cases that killed the old 8 MiB parser worker now compile and match serial bytes.

`python3 scripts/agents.py check --path .` and `git diff --check` pass. The shipping sample is recorded in `tests/test262-progress/c7d7862dbd96a608ff41b0ec7e3a7cf662e1c8d2efc349c7832be7a6526e756e.json`.


The final merge of `test262/trunk` was already up to date at `7ef9b3a1`.
No pushes, stash operations, protected gate/runner/adapter edits, changes to
shared ledgers, or edits to other worktrees or Bowser were made. Progress is
recorded through `scripts/test262-progress.py record` in a new per-measurement
file. An early language run was invalidated when a build replaced its executable;
its clean final reruns use immutable binary copies. Failed intermediate compile
attempts and rejected prototypes are not reported as passing final gates.

Reproduction helpers:

```sh
# Build via the task's release-build exception, in private targets; use the
# agent wrapper for test builds. These commands assume sources already fetched.
python3 scripts/prepare-independent-corpus.py --sources "$PWD/target/bench/src" \
  page-youtube-base page-youtube-all octane-mandreel tooling-typescript-transpile
python3 scripts/parallel-frontend-measure.py \
  --base BASE_RELEASE --base-timed BASE_CPU_REPORT_RELEASE --candidate CANDIDATE_RELEASE \
  --inputs INPUT_DIRECTORY --prepare-inputs --output OUTPUT_DIRECTORY --cpus 8-15 --rounds 2
# For --page-parts, pass the corresponding frontend_probe executables instead.
# Layout replay: a JSON list of complete script paths, old record or '-', outputs.
FERROSCRIPT_COMPILER_THREADS=4 frontend_layout_probe PARTS.json PREVIOUS.layout OUT.wasm OUT.layout
```
