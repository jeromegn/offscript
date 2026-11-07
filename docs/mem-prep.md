# Preparation: consume eager AST statement regions

Branch `agent/mem-prep`; session started by merging `test262/trunk` (merge
`c43b3c31`). This extends the semantic-table retirement in `b90f7c70`.
The 60 MB / 14k process-fault target is not yet established.

## Ownership and cost

The optional oxc `parse_with_statement_regions` entry point allocates direct
statements in first-level function bodies separately from the main AST arena.
That includes the large IIFE dominating base.js; splitting outer script
statements alone does not help it. Nested nodes stay with their enclosing
statement. The parent statement vector, function headers, lexer-decoded
spellings and decoded scope-packet names remain in stable storage. The change
adds no parsing pass, source copy, whole-AST clone or serialized intermediate.

Whole-script parsing, early errors, scope resolution, capture/catalog building,
static-name sorting and class-initializer emission finish before retirement.
Whole-function argument/layout analysis and var/function hoisting also precede
the first destructive callback. Each completed statement then emits its
reachable child functions before retiring its allocation region. The function
is never walked again. Deferred/native subtrees retire after their final owner
visit. Contextual-summary retries discard the first regions before reparsing.

Only eager functions that contain independently allocated regions use the
consuming emitter. Its name index borrows caller-owned source spellings and
owns decoded/scratch-cloned fallback strings; small nested emitters keep the
existing inline/borrowed-name fast path. Branch/catch/finally AST references cannot
span a retirement callback; resource cleanup records contain registers only.
A parse-local admission journal rolls back speculative descendants if a later
statement rejects its native owner. Completed creation admissions are removed
rather than reinserted into the pending set.

Adjacent small function bodies share regions. Root visits retire the completed
source prefix; large eager bodies retire completed statement groups. Grammar
rewinds that make allocation order ambiguous retain all regions until AST
owner destruction and use the ordinary traversal.

Region arenas and their source-ordered index live only for this preparation;
there is no new global cache, worker root, or pool. A region closes at the next
statement after 3 MiB used, with a 4 MiB initial allocation and room for the
last statement. A single larger statement uses ordinary arena growth. The
index and admission journal are bounded by this parse's regions/functions;
completed prefix entries are skipped with an amortized cursor.
Output formats and static-name ordering are unchanged; no cache identity bump.

`StatementRegions::retire` is an unsafe internal ownership boundary: the caller
must finish every AST visitor and retained spelling use for the retired nodes.
The arena boxes have no destructors and do not dereference retired nodes when
dropped. Retirement is confined to the consuming callback, completed root prefixes/
traversal, and discard of an already dropped speculative AST.

The public environment override `FERROSCRIPT_STATEMENT_REGIONS=1` forces the
experiment; absent/zero keeps it disabled because measurements have not
established a standalone RSS/fault win. `FERROSCRIPT_STATEMENT_REGION_KIB`
allows bounded diagnostic sizing (64–16384 KiB). The baseline path
retains its ordinary whole-AST traversal. `FERROSCRIPT_PREPARSE_STATS=1` counts
all region arena bytes in AST totals and reports before/after region capacity.
Legacy per-body allocation attribution remains main-arena based; use the total
arena counters for regional memory, rather than deferred-subtree attribution.

## Measurements

All valid runs use an absolute cache/work path, CPU 18 or 19 under the shared
measurement flock. Main comparisons used the supplied `9ac4339f` probes;
parent comparisons use the merged `c43b3c31` probe. An initial
relative-path RSS run disabled the runtime cache and is discarded.

The initial 64 KiB-region trial released 21.1 MB of AST allocations before
placement and preserved packed output, but increased base.js RSS despite
reducing process faults by roughly 700. A capacity-sizing fix must count all
regions when reserving semantic scope tables. Even after that fix, small
freed heap regions can remain resident while bytecode storage grows; reduced
live allocation traffic alone was not a resident-memory win. The larger-region
trial tests allocations that can be returned independently by the host allocator.

Final measurements: CPU 18, RSS seven interleaved runs (least RSS, median
faults/user/sys), perf three interleaved runs (medians), Bowser probe configuration.
Wall below is the acknowledged preparation window; user/sys are whole-process
CPU from the separate RSS batch. Reference main was `9ac4339f`; its probe symlink
advanced to `41c09d51`; final reruns pin the `9ac4339f` executable.

| Script / policy | Peak MiB | Process faults | Window faults | Wall ms | User ms | Sys ms | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| base / main | 76.19 | 19166 | 15605 | 162.13 | 146.81 | 47.55 | 0.845705 |
| base / regions | 75.52 | 19171 | 15674 | 160.99 | 167.72 | 37.92 | 0.851688 |
| typescript / main | 100.07 | 26448 | 19889 | 235.76 | 222.22 | 54.49 | 1.293064 |
| typescript / regions | 100.29 | 26235 | 19942 | 233.88 | 215.47 | 55.55 | 1.289649 |

Those main comparisons include session 17's semantic retirement. Against this
session's parent probe (`c43b3c31`), the standalone region step was **not a
resident-memory win** in the seven-run repeat:

| Script | Peak MiB parent → regions | Process faults | Window faults | Wall ms | User ms | Sys ms | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| base | 73.57 → 74.97 | 19117 → 19154 | 15607 → 15673 | 161.72 → 164.78 | 125.42 → 124.42 | 41.79 → 40.76 | 0.851175 → 0.851697 |
| typescript | 98.40 → 99.64 | 26399 → 26327 | 19885 → 19753 | 260.42 → 248.49 | 198.56 → 202.98 | 57.55 → 55.70 | 1.294396 → 1.289623 |

The 1/4/16 MiB region sweep likewise did not establish a standalone RSS win.
Fixed small-script RSS varied by roughly 3 MiB between batches. With regions
disabled, instructions improved versus the parent: base 0.851090 → 0.849567 G,
typescript 1.294418 → 1.289480 G; no resident-memory win is claimed. Completed
ordinary-function admissions now retire from the pending set on this path too.

`vs-quickjs.py`, five runs, F/Q wall: base 0.181/0.163 s, typescript 0.279/0.260 s,
page 0.246/0.185 s. F/Q RSS: 74.7/35.0, 99.2/66.2, 66.2/35.1 MiB respectively;
process faults: 19207/8602, 26489/16638, 18223/8650. No page-speed win is claimed.
ELF `size` versus parent: text +25,900 B (+0.049%), data +280 B, bss +2,344 B.
Packed unit output is byte-identical. Final diagnostics release all regional
AST storage: base 21,093,104 B and typescript 19,724,368 B used, then zero.
Receipts: `target/mem-prep-whole/final/{prep,own-prep,off-prep,vsq}/`, plus
`final-{rss,own-rss,off-rss}.json`. **Keep regions disabled; 60 MiB / 14k is unmet.**

## Correctness and handoff

The focused oracle compares complete packed output (including metadata) with
and without regions. It covers base.js, typescript.js, forward captures,
hoisting, Annex B, class/private context, finally rereads, many regions and
late admission failure. It also runs with glibc freed-memory perturbation.

Forced-region encode-checked filtered corpora passed:

- linked threshold 2: 46 cases, 769 interpreter entries, 224 compilations;
- independently linked `inf`: 46 cases, no regressions, no native heat
  promotions, first-use native contexts or first-call native bodies.

Filter: `tier0-statement-regions,tier0-emission-scopes,tier0-preparse,`
`tier0-annex,tier0-arguments,tier0-class-context,tier0-class-field-captures`.
The new JS regression also passes as an ordinary whole module in both compiler
configurations.
A misplaced filter started full `--lib`; it was stopped and is not counted.

Completed Test262 runs precede the final cursor-only optimization. Its fresh
repeat waited >10 minutes for host slots and was stopped; rerun in lane-check.
Test262 selections: `language/statements/try` and
`annexB/language/statements/if`, default and optimized: 388/390 pass in each.
The two `language/statements/try/completion-values.js` failures reproduce
without regions with the same 39-versus-undefined result; they are unchanged.
The final tiered (`inf`) `language/expressions/class/elements` selection also
passed 2837/2839 in both settings; two unsupported compiler variants, no runtime
failures. Queue those three directories for context coverage. Full corpora, full `--lib` and checkpoint gates belong to the integrator.

Remaining cost: semantic checking and capture analysis still need the complete
AST before emission, and each single statement remains indivisible. Releasing
21 MB later cannot undo its initial page writes. The unchanged parent RSS
motivates profiling the pre-emission parse/scopes/catalog peak before further
emission changes; it does not prove which phase sets that peak. A compact
first-pass representation is the next architectural question. This commit
provides opt-in ownership machinery and negative evidence, not the target win.
