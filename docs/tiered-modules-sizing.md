# Tiered ES modules: sizing (2026-11-11)

This note sizes what it would take for ES modules to get the start-up path that
classic scripts have. The historical measurements come from the release CLI
(deferred bodies on top of main 521581c6). See [the Speedometer census](tiered-modules-census.md)
for the 2026-11-23 measurement at f620f002.

## Current implementation

| Path | Top level | Functions | Persistent cache |
| --- | --- | --- | --- |
| Classic script with `run --tiered` | Tier 0 | Tier 0 and hot native batches | Lazy unit, first-call records and tier-up batches |
| Eager module graph | Native wrapper | Eager native | Eager module unit keyed by text |
| Module graph with `run --tiered` | Native wrapper | Tier 0 and hot native batches for eligible bodies | Lazy unit keyed by text and policy, plus first-call records |
| Bowser automatic modules | Native wrapper | Eager on a module cache hit, tiered on a large cold miss | A background eager fill uses the same source-only key as the eager loader |

Stages 0–2 below are implemented. The earlier module loader gap is closed
through the module embedding hooks. `Host::load_module` supplies the fetched
text, referrer and URL, and `Host::compile_native` can compile the unit in a
killable process. Modules keep their native environment setup and generator
or async-generator wrapper. The lazy descriptor carries the module grammar
context, and module scope reads preserve live bindings and the exporter's
TDZ. See [tiered module functions](tiered-module-functions.md) for the
current scheduling, retention and Speedometer results.

The original estimate targeted first-visit compilation. Eleven-suite
product measurements show that a repeat cache hit restores the ordinary
eager code path. When the background compiler shared foreground admission,
it spent the startup gain. The measured graph-gated queue with a separate
compiler reservation retained most of the gain. Both warm paths loaded the
same eager cache artifacts. When optional fills were refused under a 256 MiB
budget, the ordinary loader took over after three deferrals per key. All
eleven suites loaded only eager units by visit four.

## Historical cost before module caching

Both workloads were run three ways:

- the same code as a classic script, native (`run x.js`);
- the same code as a classic script, tiered (`run --tiered x.js`);
- the same code as a one-module graph (`run x.mjs`), which is always native.

The page benchmark does not run as a module: it is sloppy-mode code. A single
module isolates the per-module cost; a graph of several modules pays it once per
module.

"Script-cold" means the runtime is cached but the script is not. Medians of
three script-cold runs and eight warm runs, CPUs 20–23.

| Workload | Mode | Script-cold wall | Script-cold instructions | Warm wall | Warm instructions |
| --- | --- | ---: | ---: | ---: | ---: |
| tooling-acorn-i1 (285 KB parsed) | classic native | 887 ms | 15.4 G | 378 ms | 3.96 G |
| | classic tiered | 636 ms | 11.5 G | 523 ms | 5.34 G |
| | module (native) | 833 ms | 13.6 G | **818 ms** | **11.4 G** |
| app-vdom-i1 | classic native | 250 ms | 4.52 G | 51 ms | 0.63 G |
| | classic tiered | 175 ms | 4.65 G | 68 ms | 0.92 G |
| | module (native) | 191 ms | 4.05 G | **130 ms** | **1.83 G** |

What the table shows:

- **Warm, the gap is caching.** A warm module run is about a cold one minus
  the runtime: acorn-i1 818 ms against 378 ms as a cached classic native
  script and 523 ms tiered; app-vdom-i1 130 ms against 51 and 68.
- **Cold, the gap is tiering.** Script-cold, a module costs what the classic
  native script costs: acorn-i1 833 against 887 ms. Classic tiered is 636 ms
  (−24%) and 175 against 191 ms for app-vdom-i1.

## Original staged plan

**Stage 0. Cache module units across runs (1–2 days).**

- Compile each module as a position-independent unit and store its native code
  and link record under a stem bound to its source digest, options and build,
  as independent script units are.
- Link with `link_independent_script`.
- Delivers warm modules at about classic-native warm speed: acorn-i1 from
  818 ms to about 380 ms, app-vdom-i1 from 130 to about 51 ms.
- Low risk: the module record and the prelude are unchanged.

**Stage 1. A module-graph embedding API (3–5 days, in parallel with stage 0).**

- Implement the docs/modules.md loader for embedders: a load hook the host
  answers with a compiled (cached) module unit, and a page entry for
  `<script type="module">` and import maps.
- Delivers module pages in Bowser's Ferroscript engines. Today they fail.
- Mostly API and host work. The runtime side exists.

**Stage 2. Lazy and tiered function bodies inside natively compiled module top levels (1–2 weeks).**

- Pass the lazy policy into `compile_dynamic_unit` for modules. The wrapper
  (InitializeEnvironment, the `fs_module_environment` hook, import
  installation, top-level await) stays native.
- Nested functions become deferred: tier-0 bytecode, the deferred-bodies
  record, tier-up batches.
- Work items:
  - the bytecode compiler and native promotion must read and write names that
    resolve to a module environment through the general `Scope` path (no
    static slot or capture-slot sites for them), so imports stay live and keep
    their TDZ;
  - a lowering for `import()` (the prelude intrinsic with the referrer key) and
    for `import.meta`;
  - a module-context bit in the lazy descriptors;
  - tests for live bindings across tier-up.
- Delivers cold module start-up like classic tiered: acorn-i1 about 833 to
  640 ms, app-vdom-i1 about 191 to 175 ms. Warm runs keep stage 0's cache.

**Stage 3, later and optional. Interpret module top levels (2–3 weeks).**

- A bytecode op for the environment hook.
- Generator and async-generator wrappers in tier 0.
- Hoisted functions instantiated in the prologue, for cycles.
- The top level runs once per page, so the gain is smaller than stages 0–2.

**What could go wrong:**

- **Live bindings and TDZ across modules.** Any cached or slot read of an
  import breaks them silently. Stage 2 must keep those reads dynamic, and
  needs tests across tier-up and promotion.
- **Cycles.** InitializeEnvironment must create hoisted functions before
  evaluation. A native wrapper (stages 0–2) keeps that; stage 3 has to
  reproduce it.
- **Async evaluation order.** The prelude owns it and does not change through
  stage 2.
- **Cache keys.** Key by source digest, never by URL or modification time, as
  for scripts. The URL is only the module's name.

**What I would not do:**

- Bundle modules into classic scripts for tiering. Live bindings, top-level
  await ordering and per-module caching would all be lost or emulated.
- Interpret the module prelude.

## Further work

Interpreting module top levels remains optional. The wrapper runs once
per module evaluation and drives the existing linking and async semantics.
The measured cost of running the eager cache fill alongside first-visit
work comes before any change to the wrapper.
