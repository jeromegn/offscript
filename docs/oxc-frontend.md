# Oxc frontend: module graph analysis

Branch `agent/oxc-frontend`, starting at `856ed8be` (session 24).

## Changes

- Merged main `a71575b5` in `e5304798`, including the default preparser and
  retained startup preparation. Combined the conflicting lazy identities as
  `tier0-preparse-arguments-bootstrap-text-oxc-v87`.
- Module graph discovery and in-memory graph preparation now parse and validate
  with oxc. No Boa AST or interner is built for graph analysis.
- Static requests, typed JSON/text attributes, literal dynamic imports (including
  nested functions), namespace requirements, import.meta, top-level await and
  async iteration come from the checked oxc AST/module record.
- Static requests are deduplicated before copying their names or resolving files.
  In-memory graphs reuse their edge table without copying request names, and
  linked graphs skip unused optional-runtime feature selection.
  Dynamic import options are borrowed rather than cloning expression subtrees.
  Unresolved static edges still fail at compilation; unresolved literal dynamic
  edges remain runtime rejections. Unsupported import phases remain rejected.
- A module-only oxc feature visitor shares the existing feature trigger policy.
  It selects RegExp, normalization, Temporal and Intl in one traversal, including
  reflection, destructuring, templates, dynamic code and constructor calls.
- Numeric indexing uses semantic symbol/reference IDs to prove single-declaration
  numeric bindings whose writes are updates. Captured writes, parameter/var
  collisions, redeclarations and shadowed names retain the general fallback.
- Module capability checking now separates direct-eval support from support for
  import() and import.meta; whole modules accept the latter but still reject eval.

The earlier eager oxc lowering, bulk data literals, outlining, native module
wrappers and conformance preflight migrations remain in place. The inherited
`src/conformance.rs` change was explicitly authorized by the user; no new adapter
changes are part of this step.

## Cost and lifetime audit

Graph analysis occurs once per input module. It formerly constructed Boa syntax
and interned names, then traversed them separately for requests, suspension,
module operations and four optional runtimes. Oxc now supplies validation and
module metadata directly; only owned request strings and requirement flags leave
its arena. The arena and semantic state are released before loading the next
module. The graph still owns source strings for later lowering.

Feature selection creates binding/update tables only on the first uncertain
computed key. Their lifetime is one module analysis; there is no persistent
cache. Static properties and literal safe keys allocate no proof tables. Once
all runtimes are required, subsequent modules skip feature selection entirely.
Numeric property names are not formatted just to compare them with trigger names.

The new numeric proof deliberately covers fewer value-flow shapes than the old
Boa feature analyzer: inter-binding dependencies and numeric assignment chains
can retain RegExp/normalizer code in uncertain module bundles. This is a sound
fallback, but can increase their output size. Ordinary script feature selection
is unchanged. Porting the remaining value-flow proof belongs with the later
feature/hints analysis migration. No runtime ABI or unit format changes here.

Expected benefit: remove the graph's Boa parse, interning, cloned import options
and repeated feature traversals. Instruction/time/RSS/output benefits have not
been measured. No checkpoint measurements or performance gates were run; the
integrator owns lane-check, Zoo and output budgets. Binary text/RSS/build-time
before/after measurements remain due when Boa is actually deleted.

## Validation

Logs are under `target/oxc-graph/` (uncommitted).

- Final-source full library suite: **390 passed, 0 failed, 20 ignored**
  (`lib-verified.log`), including the graph/feature unit cases and linked Unicode
  bundle with JSON imports, top-level await and eval rejection/acceptance.
- Module integration target: **20/20 pass** (`modules-final.log`).
- New ordinary JS regression: **1/1 pass**, unoptimized (`js-final.log`).
- Rebuilt CLI, module-code + dynamic-import Test262: **1762/1762 pass at each
  optimization setting** (`test262-{unoptimized,optimized}.log`).
- Filtered, encode-checked linked threshold-2 corpus: **2 variants, 0 failures**,
  eight interpreter entries, zero native compilations (`corpus-linked.log`).
- Filtered, encode-checked independent threshold-inf corpus: **2 variants,
  0 regressions**, zero native bodies/contexts/promotions (`corpus-independent.log`).
- `git diff --check` passes. `scripts/agents.py check --path .` reports only the
  inherited authorized `src/conformance.rs` change; checking this step against
  merge commit `e5304798` passes (`agents-step-check.log`).

The regression is `tests/js/oxc-module-graph-features.js`, exercised both as a
whole module graph and as an ordinary JS regression. Unit cases cover request
collection/deduplication, typed imports, nested dynamic imports, suspension,
early errors, eval capability, safe reflection/indexing and unsafe captures.

Test262 directories for lane-check:

- `language/module-code`
- `language/expressions/dynamic-import`

## Remaining stage 4 work

Next deliverable: layout and lazy fallbacks still using Boa. In particular,
`compile_unit_inner` in `src/units.rs` still calls `parse_scripts` for the
non-shell/layout path, and native
module lowering retains its recorded-layout/lazy/unsupported-syntax fallback.
Then migrate preludes, remaining feature/hints/scope analysis, probes/REPL and
non-tiered eval/Function entries. Keep the Boa comparison switch until these
consumers are migrated. Delete vendor Boa crates and Cargo entries only after
production and test references disappear. Do not expand this graph step into
those separate migrations.
