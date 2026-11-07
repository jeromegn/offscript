# Streaming preparation: sparse catalog replay

Branch `agent/mem-prep`; session starts at merge `9ef657ae`.
This step adds **off-by-default semantic/catalog replay per streamed statement**.
**Executable emission still uses the whole-file fallback. The end-to-end
RSS/fault goal is not achieved; enabling replay adds CPU work.**

## Interface and ownership

Set `FERROSCRIPT_STREAM_SCOPE_BODIES=30` for base.js, `838` for TypeScript,
and additionally `FERROSCRIPT_STREAM_SCOPE_REPLAY=1`. Empty bodies select only
the script root. Page offset is `9426` after the measured DOM prefix. Offsets
are explicit, sorted opening-brace positions, without source-name heuristics.
Every attempt logs its fallback; successful replay logs `fallback=catalog-only`.

The first pass retains owned whole-list binding/use facts. Bindings now receive
deterministic IDs grouped by list, then declaration offset/spelling. Replaying
fragments resolve their own scopes normally, then materialize only referenced
sibling/outer bindings from the summaries. Cleanup removes resolved root-use
lists in one linear pass, avoiding repeated per-reference list scans.

The ordinary catalog visitor now accepts borrowed statement lists using the
same context witnesses as semantics. Deferred-body packets and static spellings
stay enabled. Canonical maps identify whole-list bindings; child/block symbols,
scopes and catalog/function IDs remain local. Cross-statement captured flags and
first-declaration spans come from the completed summary. The summary now stops
implicit `arguments` uses at inner ordinary functions.

No AST, borrowed name, or local semantic ID survives the statement callback.
Scoping, pending-use and canonical-ID scratch are reused within the replay and
each retained buffer is capped at 2 MiB; oversized live statements can exceed
that limit before release. Catalogs/static-name sets die before arena reset.
The existing preparation catalog pool still supplies visitor scratch; replay
adds no global cache. Header witnesses are six small per-pass ASTs.
ASCII is checked once per replay, avoiding a whole-source scan per statement.

Unicode sources, nested selected contexts, named/async/generator selected
functions and non-simple/lexically enclosed parameters keep the logged fallback.
Selected parameter/implicit-environment header records, ordered function/var
hoists, enclosing contextual errors, field callbacks and globally linked IDs
are **not executable stencils yet**. Full validation always runs. No serialized
unit format or cache identity changes.

## Measurements

CPU 18, held `/data/ferro-agents/tools/.measure-cpu-18.lock`. Seven timing/RSS
samples (median wall/faults, least RSS), three perf windows (median instructions).
All runtime cache directories are absolute. Initial relative-cache RSS samples
were invalid and excluded. Pinned supplied main probes resolve to `8d575829`,
which is newer than this session's merge; default deltas include upstream
version differences and cannot be attributed to replay.

`tools/vs-quickjs.py`, first seven-run batch: wall / peak MiB / process faults. Opt-in uses
a small shell dispatcher for per-source body offsets (included in its numbers).
Runtime engines are seeded; page script units are cold.

| Workload | Main | Default branch | Opt-in scan + replay + fallback | QuickJS |
| --- | --- | --- | --- | --- |
| base | 0.202s / 74.0 / 17,964 | 0.174s / 70.0 / 18,061 | 0.270s / 72.8 / 16,967 | 0.162s / 35.0 / 8,603 |
| typescript | 0.306s / 98.9 / 25,120 | 0.262s / 94.8 / 25,230 | 0.415s / 98.8 / 24,910 | 0.240s / 66.2 / 16,638 |
| page | 0.557s / 65.6 / 16,596 | 0.198s / 65.1 / 16,626 | 0.313s / 64.8 / 16,646 | 0.181s / 35.1 / 8,651 |

Repeats were noisy: main page median 0.557s ->
0.206s, branch page 0.198s -> 0.431s;
branch TypeScript 0.262s -> 0.576s and QuickJS 0.240s -> 0.805s.
Wall ratios are not stable evidence. Interleaved RSS harness main/branch peaks
were 70.37/70.85 MiB for base and
95.80/96.30 MiB for TypeScript.

Default Bowser instructions main -> branch: base 0.872065
-> 0.875536G; TypeScript 1.323434
-> 1.327284G. Page process instructions main/default/
replay: 1.181960 / 1.185616 / 2.220307G.
Opt-in total instructions: base 1.925362G;
TypeScript 2.795844G.
No default memory win is established; small-script RSS varies by several MiB.

The following are **different intermediate stages, not equivalent complete
preparations**. Each terminates at its named phase. RSS/faults include bootstrap
and earlier phases; milliseconds/instructions cover only the named window.
Replay includes the binding scan's earlier high-water mark, but skips the full
AST/catalog/emitter fallback that follows in a complete preparation.

| Bowser phase | Peak MiB | Process faults | Window ms | G instructions |
| --- | ---: | ---: | ---: | ---: |
| base full-catalog | 71.37 | 12,540 | 22.72 | 0.082278 |
| base scan | 40.55 | 4,126 | 48.25 | 0.459722 |
| base replay | 42.08 | 4,589 | 58.16 | 0.589293 |
| typescript full-catalog | 95.63 | 18,832 | 33.98 | 0.169801 |
| typescript scan | 60.16 | 9,480 | 76.29 | 0.640283 |
| typescript replay | 63.86 | 11,670 | 93.63 | 0.814040 |

Base/TypeScript replay processes 6,992/5,326 statements and sparsely links
30,623/44,078 references. Largest catalogs own 295,864/1,181,668 bytes, excluding
semantic/name-set scratch; process peaks above include those costs.
The 1,001-declaration stress case materializes 1,003 fragment bindings (two
referenced siblings), with each catalog below 8 KiB, rather than copying the
whole binding set into every fragment. Full-source oracles match non-selected
function kinds, strictness, parameter counts and normalized captures for base
and TypeScript. Selected headers are excluded until their transactions link.

CLI ELF text main -> branch: 71,920,621 -> 71,973,723 bytes
(+0.07%), including upstream version differences.
Resident costs still include fixed runtime/code, source/lexer storage, summary
names/maps, the largest live statement, semantic/catalog scratch, final bytecode
and allocator capacity. Repeated catalogs still allocate owned descriptors and
hand scratch through the existing pool. Lower intermediate peaks do not prove
lower complete-preparation RSS, especially with the warming fallback pass.
Receipts: `target/mem-prep-replay/{rss,perf,vsq,vsq-main,vsq-replay,stages,page-perf}`.

## Validation and next step

Five focused summary/replay tests, eight parser tests, one general catalog
Unicode/context test, two external catalog oracles and five early-error tests
pass. The new JS regression passes default and unoptimized configurations.
Encode-checked linked corpus: 40 selected cases at threshold 2, no failures.
Independent corpus: 40 at `inf`, no regressions and zero native first-use/
first-call compilations. Filter: `tier0-stream-catalog,tier0-stream-scope-summary,
tier0-statement-regions,tier0-preparse`.
Test262 **`language/arguments-object` and `annexB/language/statements/if`**:
462/462 variants pass at both optimization settings with root replay requested.
Agent path check and diff whitespace check pass. Full corpora, full `--lib`,
full language/annexB and checkpoint/performance gates remain integrator checks.

Next: retain ordered hoist/header facts, assign canonical descendant scope and
catalog/function IDs, and link the per-statement catalogs into one transaction.
Then initialize one emitter from whole-list layouts, feed each live statement,
and roll back on unsupported constructs before publishing executable output.
Keep deferred-body preparsing and the checked fallback; do not enable replay by
default until it replaces work and the complete-preparation measurements win.
