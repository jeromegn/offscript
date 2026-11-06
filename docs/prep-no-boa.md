# Oxc-only tiered script preparation

Stage 2b (`3114f752`) is merged. Tiered classic scripts now prepare through
`src/tier0/direct.rs` for initial programs, page units, linked units and
independent snapshots. Preparation constructs no source Boa AST, native source
IR, selection tree or general native pass pipeline. Tiering off keeps the native
pipeline. Runtime construction is separate, shared work.

## Execution boundaries

- Validate the complete script with oxc, including every deferred body; build
  catalog scope facts and the complete static-name prefix once.
- Emit bytecode only for functions reachable through interpreted parents.
  Unsupported functions retain their existing first-call native descriptors.
- Borrowed-frame islands (classes, object methods, regexp/template sites,
  async/generator creators and declaration helpers) retain source ranges and
  data recipes. Their first evaluation compiles a native helper from that range;
  subsequent evaluations reuse its installed body.
- Contextual arrows use a deferred creator with the original scope, this,
  arguments and constructor metadata. The creator compiles when evaluated;
  its returned functions preserve independent identity and captured state.
- Unsupported roots use a deferred native script entry. Native lowering owns
  their declaration instantiation and completion when that entry executes.
- Unoptimized tables use a shared funcref trampoline/factory. Table/layout-mode
  guards no longer send script preparation through the native frontend.

Native helper dispatch borrows the raw four-argument frame ABI. It allocates no
JavaScript Function at each helper evaluation and bypasses ordinary call healing
and budget adjustment. Its tail dispatch publishes the code index for shared
scalar adapters. Helper installations use the existing lazy namespace, caches,
linking and source relocation. Native source compilation (including eval and
Function requests made during execution) still uses Boa syntax until stage 3.

Initial and dynamic classic-script entry paths reject any tiered preparation
that would fall through to the native frontend. Thus the corpus cannot silently
pass by reverting to Boa. Existing direct-preparation tests also inspect phase
records for native preparation and round-trip cached independent-unit metadata.
Native compiles now use stage 2b's authoritative scope materialization, replacing
the old guarded layout audit. Bytecode physical layouts remain in `Body`;
by-name outer resolution bridges interpreted parents and native children.

## Format, ownership and costs

Tiered lazy cache identity is **v51**. Deferred-helper tags live in the existing
serialized body-context directory; contexts are shared by helper kind within a
unit. The bytecode directory contains zero entries for deferred helpers. No
placeholder function descriptor is retained for the script root.

Island planning retains start/end offsets in its existing site records, rather
than allocating another map per emitted body. Source positions for deferred
helpers are converted to UTF-16 in one ordered scan, avoiding repeated scans of
the source prefix. The oxc arena/catalog and preparation maps die after emission;
source and immutable descriptors use the existing program lifetime. No process
cache or unbounded queue was added. Existing lazy native code caches own compiled
helpers; source functions/objects are still created independently at evaluation.

Expected benefit: remove the remaining whole-script native preparation costs,
particularly fixed costs on small scripts. This moves native compilation to
execution; it does not establish an end-to-end improvement. First use still
copies/wraps its source range, builds Boa syntax plus an oxc scope catalog, runs
native passes, compiles Wasm and links it. Unsupported roots can move an entire
script's native work to its entry. Initial data flattening still copies payload
bytes, and initial units retain a small duplicate directory. No RSS claim.

## Validation

- Focused corpus at inf: deferred fixtures, native islands and lexical contexts,
  both optimization configurations: 8 cases, 102 interpreter entries,
  58 native compilations, zero failures. A further statement-island/deferred
  selection passes 6 cases with 221 entries and 24 native compilations.
- Focused corpus at 2 adds eval expressions: 10 cases, 95 interpreter entries,
  73 native compilations, zero failures. Text/binary encoding check enabled.
- Direct-preparation tests cover initial and independent linked units, source
  metadata, cache round-trip and script completion (including deferred roots).
  Linking covers both optimization settings at thresholds inf and 2, including
  cross-script globals exported by a deferred root. Reentry checks cover both
  interpreted and deferred roots; native root completion is local to each call.
  The focused reentry test passes for both entry forms.
- New JS regressions: `tier0-deferred-preparation` and `tier0-deferred-root`;
  pass ordinary compilation with default and unoptimized options. The final
  tagged-template/deferred selection passes 4 cases at threshold 2. A focused
  independent-unit selection passes 4 cases at inf without hot compilation.
- Test262 at threshold 2: `language/statements/with` and
  `language/expressions/arrow-function`, 825/825 in the fast configuration.
  The required optimized rerun also passes all 825 variants.

## Checkpoint measurements and next step

No checkpoint gates or performance measurements were run in this session, per
lane instructions. The previous session's agent-profile preparation samples were
base.js 1.383G instructions / 0.221s (Bowser) and dom-shim.js 55.85M / 17.68ms;
**these are historical, not measurements of this commit**. Current preparation
and first-use costs must be supplied by the integrator's checkpoint.

`examples/tier0_units.rs` now reports native compilation request/descriptor counts,
translation time, Wasmtime time, link time and total compile time per visit.
Run its independent dom-shim+base load at `FERROSCRIPT_TIER_THRESHOLD=inf`,
`PROBE_CONFIG=quick`, with a private cold cache to identify first-use native
compiles without hot tier-ups. Its existing frontend timings separate the two
scripts. Threshold 2 additionally measures native promotion. Profile rows count
cache misses; warm native-cache hits are not fresh compilations. Keep fixed
runtime/engine compilation outside source preparation, as existing probes do.

Integrator: run lane-check with `language/statements/with` and
`language/expressions/arrow-function`; additional useful selections are
`language/expressions/class`, `language/statements/async-function`,
`language/statements/generators`, `language/statements/try` and
`annexB/language/functions`. Replace Boa at these deferred compile points in
stage 3, then assess native first-use cost before increasing interpreter coverage.
