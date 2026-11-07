# Streaming preparation: binding pre-scan

Branch `agent/mem-prep`; session merge `42406ff0` brought in `910c4b9f`.
`acb0f56b` preserves production deferred-body packets while streaming. This
session also wires an **off-by-default binding pre-scan** into preparation.
**Catalog construction and bytecode emission still use the whole-file fallback.
The end-to-end RSS/fault goal is not achieved.**

## Interface, ownership and current scope

Set `FERROSCRIPT_STREAM_SCOPE_BODIES=30` for base.js or `838` for TypeScript;
values are sorted opening-brace byte offsets. An empty value scans only the
script root. Offset selection remains explicit, not a source-name heuristic.
Every opt-in attempt logs a fallback reason; successful scans log
`fallback=summary-only` and their statement/deferred/binding counts.

`Parser::parse_statements` now keeps general deferred-body preparsing enabled.
A statement callback borrows its sorted scope packets, function ranges and
static names. Those buffers are truncated before the statement arena resets;
live parent prefixes remain intact. Index buffers above 2 MiB shrink after use.
Selected lists and preparsable ancestors containing them remain eager. Literal-
only preparsing and allocation profiling remain disabled on this API.

The pre-scan runs ordinary semantic analysis per statement through
`SemanticBuilder::with_streamed_statements`. Four small context headers borrow
the live statement: no AST clone, expression copy or complete-list AST remains.
Anonymous headers introduce no fake global binding. Scan-local semantic tables
are cleared between statements and retained only while total capacity <=2 MiB;
there is no new thread-local cache. Oversized live statements may exceed that
limit, then release their reusable capacity.

For base, 6,992 statements retain 6,548 list bindings while 11,531 functions
remain deferred; TypeScript has 5,326 statements, 5,173 bindings and 14,084
deferred functions. Largest live statement storage is 367,840 / 2,857,360 bytes;
the four headers use 768 bytes. Each statement still creates fresh semantic
builder ancestry/unresolved scratch; only the scoping tables are pooled.

Owned list facts contain decoded names, declaration spans/flags and grouped
read/write uses. Selected headers supply parameters/self names. Resolution runs
only after all sibling declarations arrive, marking nested-function captures
and propagating unresolved uses to the parent list. Cross-statement lexical
conflicts, dynamic with/eval, selected lexical/non-simple parameter contexts,
parser diagnostics, rewinds and missing bodies take the general fallback.

These facts are **not a complete early-error or capture/catalog stencil**.
Enclosing contextual checks, implicit arguments/this/super/private environments,
field initializer callbacks, ordered function hoists and canonical semantic/
catalog IDs still need integration. No summary enters executable emission or
replaces complete source validation. No unit format/cache identity changes.

## Measurements

CPU 18 under `/data/ferro-agents/tools/.measure-cpu-18.lock`. Seven RSS/timing
runs (least peak, median process faults/timing), three acknowledged perf windows
(median instructions). Runtime caches use absolute directories. Both sources
keep production deferred-body preparsing on. `PROBE_STOP_AFTER_PHASE=1` in
`examples/tier0_prepare` terminates at the requested completed phase, before
later allocations overwrite its process high-water mark.

The scope scan performs semantic binding work as well as parsing; the parse
row alone does not. These are different intermediate stages, **not equivalent
complete preparations**. Runtime setup/source and earlier phases contribute to
RSS/process faults; instructions and milliseconds cover only the named window.

| Bowser phase | Peak MiB | Process faults | Window ms | G instructions |
| --- | ---: | ---: | ---: | ---: |
| base parse | 58.53 | 9,424 | 45.44 | 0.334205 |
| base scopes | 65.57 | 11,553 | 26.52 | 0.080249 |
| base catalog | 69.98 | 12,693 | 26.02 | 0.084829 |
| base scan | 37.88 | 4,189 | 61.09 | 0.458264 |
| typescript parse | 72.05 | 12,860 | 72.31 | 0.492428 |
| typescript scopes | 86.29 | 16,539 | 26.73 | 0.101312 |
| typescript catalog | 93.25 | 18,931 | 39.52 | 0.173956 |
| typescript scan | 57.64 | 9,499 | 104.08 | 0.641670 |

Real preparation still performs the scan **plus** the general compiler when
opted in; it is a CPU regression and must stay disabled. Its resident-memory
numbers include allocator warming from the extra pass, not just AST lifetime.

| Bowser preparation | Default G instructions | Opt-in G instructions | Opt-in MiB | Opt-in process faults |
| --- | ---: | ---: | ---: | ---: |
| base | 0.851054 | 1.310106 | 70.61 | 17,483 |
| typescript | 1.300484 | 1.945054 | 96.00 | 25,079 |

Pinned supplied main binaries resolve to `41c09d51`, not the brief's old
`9ac4339f`. The branch contains other upstream changes; default-path deltas
cannot be attributed to enabling streaming. Small-script RSS varies by several
MiB on this host; do not treat those deltas as wins.

`tools/vs-quickjs.py`, seven runs: wall is median, RSS least, faults median.
Repeated wall measurements were noisy (including substantial descheduling);
no end-to-end speed win is established by the main/branch wall differences.

| Workload | Main wall / MiB / faults | Branch wall / MiB / faults | QuickJS wall / MiB / faults |
| --- | --- | --- | --- |
| base | 0.408s / 71.4 / 19,177 | 0.191s / 70.1 / 18,633 | 0.229s / 35.0 / 8,604 |
| typescript | 0.996s / 96.2 / 26,384 | 0.402s / 94.8 / 25,978 | 0.371s / 66.2 / 16,638 |
| page | 0.307s / 63.8 / 16,938 | 0.270s / 65.0 / 16,560 | 0.245s / 35.0 / 8,653 |

Default Bowser instructions main -> branch: base 0.853199 -> 0.851054G; TypeScript 1.296987 -> 1.300484G.
Page main: 1.165584G instructions. Page candidate: 1.158620G instructions. Page candidate-scan: 1.611605G instructions.
Opt-in page: 0.262s, 64.74 MiB, 16,353 faults; check output `object,object,object,undefined`.

Receipts: `target/mem-prep-summary/{rss,perf,vsq,vsq-main,scan,page-perf}`.
CLI ELF text main -> branch: 71,684,999 -> 71,831,557 bytes (+0.21%);
data +1,416, bss +3,448 bytes, including upstream merges. Default/opt-in fixture
unit sizes match (base 1,474,466, TypeScript 1,936,529 bytes; native text 4,096).
Fixed runtime/code, source/lexer storage, largest live statement, semantic and
catalog data, emitted buffers and allocator capacity remain material costs.

## Validation and next step

Ten focused parser/summary tests pass, including deferred packet lifetime,
10,000 deferred statements with bounded storage, nested selected lists, rewinds,
lexical conflicts, hoists, named functions and artificial-wrapper-name collisions.
External full-AST oracles for base and TypeScript match selected-list binding
sets and nested-function capture marks. Five isolated early-error tests pass.
The new JS regression passes both compiler configurations. Encode-checked linked
corpus: 38 selected cases at threshold 2; independent corpus: 38 at `inf`, zero
regressions/native compilations. Filter: `tier0-stream-scope-summary,tier0-statement-regions,tier0-preparse`.
Test262 `language/statements/block` and `annexB/language/statements/if`: 42/42
variants pass in default and optimized settings. `scripts/agents.py check --path .`
passes. The earlier unmerged statement-region experiment remains disabled
(`FERROSCRIPT_STATEMENT_REGIONS`); retain its integrator selections
`language/statements/try` and `language/expressions/class/elements` (not rerun here).
Full `--lib`, full corpora, language/annexB and performance gates remain
integrator checks; they were not run as lane checkpoints.

Next: preserve ordered hoist/header and enclosing-context facts, assign stable
scope/binding/catalog IDs from the summaries, and feed streamed statements to
catalog/emission with transaction rollback. Per-statement semantic IDs currently
die with their statements; grouped list binding facts alone cannot replace the
emitter's scope layout. Keep deferred-body preparsing and the checked fallback.
The measured intermediate peak/fault reduction supports that work, but does not
establish the final preparation peak or a QuickJS memory win.
