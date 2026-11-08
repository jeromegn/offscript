# Isolate jawsm's Boa frontend (WP3)

Base: `ee320280`. Merged `test262/trunk` at session start (`56e02f2f`)
and again before final validation (`ee320280`), without conflicts.

## Change and deletion boundary

`vendor/jawsm/src/boa_lowering.rs` owns every jawsm Boa AST reference:
script entry points, syntax visitors/lowering, lazy compatibility outlining,
argument-forwarding recognition, global-name analysis, and the class/creation
compatibility bridge formerly in `oxc_classes.rs`.

Jawsm's default `boa-fallback` feature enables that module and optional
`boa_ast` dependency. Jawsm did not directly depend on `boa_parser`.
Shared translator state, Oxc lowering, shape facts and Wasm emission remain
available without the feature. `lazy::BodyKey`, its legacy lookup table,
class source overrides, body scopes and Annex B compatibility scopes are gated.

The shared emitter uses a jawsm-owned symbol wrapper and `IdentifierName`.
Boa implements that trait inside the optional module. Source reflection uses
jawsm-owned `Position`/`Span`; conversion from Boa stays in the optional module.
Direct-eval setup emits the same `this` sequence directly instead of creating
a synthetic Boa expression. No serialized format or lazy-cache identity changes.

Cross-lane changes required for this boundary: moved the Boa bridge out of
`oxc_classes.rs`, exposed its shared shape fields/helper within the crate, and
added four cfg guards around saved compatibility state in `oxc_creations.rs`.
No Oxc lowering algorithm changes. Two stale test-only `String`/`Name`
conversions in `await_keyword_transformer.rs` were fixed to compile jawsm
unit tests; runtime code in that file is unchanged. The moved resource fixture
now uses a valid initializer in a block and checks Script-level rejection,
matching the existing preflight rules.

Root Ferroscript still depends directly on Boa and enables jawsm's default
feature. WP1/WP2 must finish their callers and dependency wiring before the
whole engine can disable/remove Boa. This change independently builds jawsm
without any Boa crate.

## Cost model

This is a deletion seam, not a claimed default-build runtime optimization.
Default translator containers, source ownership, AST lifetimes and emitted
instruction ordering stay unchanged. Positions have two nonzero u32 fields;
a span has two positions, matching the previous compact representation.
The feature-off consumer also asserts their sizes at compile time (8/16 bytes).
Conversions and identifier trait calls allocate nothing; dispatch is static.
Feature-off builds omit the four Boa-only translator fields and frontend code.
No cache, root, queue, per-element conversion loop or source clone was added.
Removing the remaining dependency graph should lower fixed code/build cost;
RSS improvements require measurement after WP4, particularly because ordinary
Oxc preparation already avoids fallback parsing.

## Validation and measurements

Receipts: `target/mem-prep/` (local scratch, not committed).

- Jawsm feature-off library check: passed through a minimal scratch consumer
  with `jawsm = { path = ".../vendor/jawsm", default-features = false }`.
  Its Cargo tree contains **zero Boa packages** (unused patch warnings excluded).
- Jawsm `boa_ast`/`boa_parser` references outside `boa_lowering.rs`: **zero**.
  Engine `src/` still has 90 `boa_ast` occurrences in 7 WP1/WP2 files.
- Root library: 461 passed, 22 ignored, zero failures.
- Focused `tests/js` in default/unoptimized configurations: 12 passed.
- `FERROSCRIPT_CHECK_ENCODE=1` tier-0 selection at threshold 2: 18 cases,
  157 interpreter entries, 49 compilations, zero failures.
- Encode-checked independently linked selection at `inf`: 18 cases, zero
  regressions, zero heat promotions or first-use/call native compilations.
- Filters: source positions, native/direct eval (including retention), tagged
  templates, shared source sites, arrow super, field names, contextual ranges.
- Moved jawsm resource-declaration unit tests: 2 passed.
- Test262 direct eval + tagged templates: 384 variants per configuration;
  378 pass / 6 existing failures in both default and unoptimized modes,
  identical to the supplied main CLI, with zero lost passes/status changes.
- Final metrics use release-profile probes/CLI on CPU 15 with its prescribed
  lock, one compiler/Rayon thread, warm fixed runtimes and cold script units.
  Work paths are absolute; a rejected relative-path RSS trial rebuilt the
  fixed runtime and is excluded, as is an earlier mismatched-profile trial.

Release measurements against published main `ee320280`, main -> candidate
(3 counter runs / 5 RSS runs; instructions/cycles are preparation-window medians,
RSS is the least whole-process high-water mark; faults/CPU are process medians):

| Bowser source | Instructions G | Peak RSS MiB | Minor faults | User+sys ms |
| --- | --- | --- | --- | --- |
| base.js | 0.860966 -> 0.860985 | 58.47 -> 59.18 | 10,039 -> 9,990 | 133.5 -> 131.3 |
| typescript.js | 1.267386 -> 1.267382 | 79.73 -> 80.61 | 17,104 -> 17,062 | 199.2 -> 197.2 |

Cycles: base 468.1M -> 473.8M; TypeScript 771.1M -> 774.2M. Phase faults:
7,083 -> 7,083 and 11,094 -> 11,088. Instructions differ by <0.01%; these
RSS/timing deltas establish no runtime memory win. Small floor RSS is
28.66 -> 29.26 MiB (below the host's ~3 MiB noise threshold); faults 1,644 -> 1,609.

Wasm sizes are identical: base 285,282 B; TypeScript 355,904 B. Both native
shells remain 4,096 B. Host ELF text/data/bss total changes: probe +4,080 B,
CLI -8,216 B.

Head-to-head (`vs-quickjs.py`, 5 runs): base 0.124 / 0.159 s, TypeScript
0.200 / 0.235 s, page 0.155 / 0.172 s (Ferro / QuickJS-NG). Page peak RSS
65.4 / 35.1 MiB; faults 11,427 / 8,680. Remaining memory gap is not solved
by this structural change.

The scratch consumer declares an empty `test262-cache` feature because the
required agent build wrapper always supplies that feature. Builds still use
`scripts/agent-cargo.sh`; Cargo lock generation/tree inspection do not build.

Suggested Test262 merge selections: `language/eval-code/direct` and
`language/expressions/tagged-template`. Full corpora and broader Test262 remain
the integrator's checkpoint responsibility under the lane rules.

## Risk and next step

The primary risk is a missed shared API behind the feature boundary, rather
than an intentional behavior change. Both feature configurations are checked.
Keep the feature enabled until WP1/WP2 remove fallback callers; then remove the
module, cfg-only state, public compatibility reexports and Boa dependency.
