# Eager AST arena storage

Branch: `agent/oxc-arena`. Session baseline: `b8f43003`, the required merge of
`test262/trunk` (`3b1c4b94`) into the earlier exact-size list change `c9ba1e13`.
No unit format or lazy-cache identity change. Parser changes stay outside
preparse and the statement-list path owned by mem-prep.

## Change and cost model

Extend scratch-then-exact-size finalization to comma expressions (including
parenthesized sequences), template substitutions, class-body members, and
array/object binding patterns. These builders previously retained geometric
arena growth buffers and final spare capacity. Ordinary single parenthesized
expressions and no-substitution templates retain their existing direct paths.

The existing `AstList` stages four entries inline and spills larger lists to
movable heap storage. Finalization bulk-moves elements once into exact-size
arena storage, then releases scratch. No boxed subtree cloning, string decoding,
new cache, or retained pool is introduced. Returned AST types, element ordering,
spans, and rest bindings are unchanged. Temporary heap capacity is input-sized;
it can overlap its final arena allocation briefly, and jemalloc may retain
released pages. The process measurements include these costs.

## Arena measurements

`PROBE_SCOPE_STATS=1`, release `tier0_prepare`, full production parse and semantic
analysis. Bytes are arena usage, not resident memory. Semantic counts match
before/after: base 23,236 scopes / 35,823 symbols / 152,840 references; TypeScript
44,288 / 64,869 / 240,956.

| Full parse arena bytes | Baseline | Candidate | Change |
| --- | ---: | ---: | ---: |
| base.js | 40,674,608 | 40,290,640 | -383,968 (-0.94%) |
| typescript.js | 46,053,248 | 45,884,000 | -169,248 (-0.37%) |

The previous visitor attribution at `c9ba1e13` measured eager arena usage at
19.632 / 18.449 decimal MB, with reachable payload 18.928 / 18.074 MB and vector
spare 0.058 / 0.029 MB. This session's table is a full-parse comparison; it does
not establish new eager-only totals. Reserved chunk capacity was 33.537 MB in
both eager workloads; unused capacity does not imply resident pages.

## Process measurements

Release builds use `scripts/agent-cargo.sh rustc --release`. Measurements run on
CPU 18 under `/data/ferro-agents/tools/.measure-cpu-18.lock`, with one compiler
and Rayon thread. All work/cache/TMPDIR paths are absolute and inside this
worktree. Local baseline binaries were built before the parser edits. Main's
probe and CLI are frozen by copying them before measurements; hashes are in
`target/oxc-arena/session2/main-binaries.sha256`.

Seven interleaved processes (`rss-measure.py`, minimum peak RSS / median
process faults); five source-cold preparation windows (`prepare-measure.py`,
Bowser configuration, median user instructions and wall seconds).

| Local baseline -> candidate | base.js | typescript.js |
| --- | ---: | ---: |
| Peak RSS, MiB | 72.64 -> 72.61 | 97.69 -> 97.67 |
| Process minor faults | 18562 -> 18499 | 25896 -> 25855 |
| Preparation instructions, G | 0.843606 -> 0.843793 | 1.288473 -> 1.286855 |
| Preparation wall, s | 0.16425 -> 0.15879 | 0.32833 -> 0.34726 |

Local faults fall 0.34% / 0.16%; instructions move +0.02% / -0.13%. RSS is
effectively unchanged. Wall/cycles are noisy (base cycles -5.5%, TypeScript
+6.1%); no speed or resident-memory improvement is established for this change.
Warm-script process faults are 2,132 -> 2,123, within small-process variation.

| Frozen main -> candidate (includes earlier lane work and merged changes) | base.js | typescript.js |
| --- | ---: | ---: |
| Peak RSS, MiB | 75.77 -> 72.16 | 100.60 -> 96.78 |
| Process minor faults | 19056 -> 18499 | 26259 -> 25867 |
| Preparation instructions, G | 0.853194 -> 0.843665 | 1.297235 -> 1.286666 |

Main comparisons include `c9ba1e13` and the trunk merge and cannot isolate this
session. Wasm output stays 1,474,466 / 1,936,529 bytes. Native CLI file size is
88,683,824 -> 88,809,856 bytes; ELF text/readonly data 71,703,203 -> 71,819,139
(+0.16%), writable data 1,294,968 -> 1,295,224 and BSS 19,968,532 -> 19,971,092.
These file/layout quantities are separate from resident memory.

Seven-run `vs-quickjs.py` candidate/QuickJS results, same harness and CPU:

| Workload | Wall s (F / Q) | Peak RSS MiB (F / Q) | Process faults (F / Q) |
| --- | ---: | ---: | ---: |
| print(0) preparation | 0.016 / 0.002 | 33.0 / 15.8 | 2,158 / 233 |
| base.js preparation | 0.187 / 0.170 | 72.0 / 35.0 | 18,527 / 8,603 |
| typescript.js preparation | 0.286 / 0.257 | 97.1 / 66.2 | 25,893 / 16,639 |
| page preparation + run | 0.213 / 0.205 | 64.9 / 35.2 | 16,535 / 8,651 |

These complete-process timings differ from the preparation-only windows above.
The overall QuickJS wall-time, RSS and fault-count targets remain unmet.

## Checks

- `--lib`: 404 passed, 18 ignored, no failures.
- `arena-list-growth` and `arena-lists`: four whole-module runs pass across
  default and unoptimized compiler configurations.
- Filtered tier 0 corpus at threshold 2 with encode checking: eight cases,
  16 compilations, no failures. Independent corpus at threshold infinity:
  eight cases, zero regressions, zero native contexts/bodies or heat promotions.
- Test262 `language/expressions/comma` and
  `language/expressions/template-literal`: 125 / 125 variants pass in each of
  unoptimized and optimized configurations (63 selected files).
- `scripts/agents.py check --path .` and `git diff --check` pass.

`arena-list-growth` covers 2, 3, 4, 5, 16, 17 and 65 elements, comma-expression
results and evaluation order, array/object rest bindings, class-member lookup,
nested templates, and tagged-template raw/cooked text. It requires no eval or
`new Function`, so ordinary whole-module and tiered corpus modes both exercise
it. Existing `arena-lists` and preparse header/array regressions remain selected.

For the integrator: focused Test262 selections are
`language/expressions/comma` and `language/expressions/template-literal`.
Broader parser coverage belongs to `language/` in the later thorough gate.
No runner, adapter, gates, agent scripts or progress ledgers were changed.

## Remaining costs and next step

This is a small recurring-allocation win; the overall QuickJS memory target
remains unmet. Most eager storage is live AST payload. The previous visitor
found base's largest node totals in static members (41,094 x 64 bytes),
identifier names (57,886 x 32), and identifier references (47,772 x 32).
Expression and Statement enums are 16 bytes; arena Boxes are pointer-sized.
Generated layout assertions and macro field ordering already remove much
ordinary padding. Span deliberately has pointer alignment, and identifier
strings retain pointer, length and precomputed hash. Reducing these layouts
needs coordinated AST/macro/generated-code work and must preserve references,
node IDs, spans and semantic IDs; changing field order alone is insufficient.

Decoded text in the prior eager visitor was only 14,650 / 1,138 bytes, with
339 / 189 duplicate bytes, so string interning is not a promising next target
for these workloads. Remaining growth builders include decorators, imports,
using declarations and switch consequents; statement-list edits remain for
mem-prep. Re-profile after incremental parsing lands before pursuing schema
changes. Scratch logs and measurement scripts are under
`target/oxc-arena/session2/`; no diagnostic instrumentation is delivered.
