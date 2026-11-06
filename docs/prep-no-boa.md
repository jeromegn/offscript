# Direct tiered preparation

This is a guarded migration, **not complete removal of Boa from every tiered
preparation**. `src/tier0/direct.rs` prepares supported classic-script roots from
one oxc parse, semantic pass and engine-owned catalog. Initial programs, page
units, linked scripts and independent script snapshots use it. Tiering off keeps
the existing pipeline.

## Implemented path

- Emit script-root bytecode, source descriptors, static-name prefixes, function
  creation recipes, setup records and directories directly into unit data.
- Emit only bodies reachable through interpreted parents. A function needing a
  native island becomes a first-call native function; its descendants stay with
  that native compilation. The existing compiler parses only that function's
  source range on demand. This deliberately reduces interpreter coverage.
- Use the existing shared runtime entry and lazy factory, with independently
  linked namespace/source/name/recipe/bytecode relocations. Cache identity is v50.
- Initial/page units encode small entry functions; they skip the general native
  source-function passes. Custom hooks that generate native functions keep their
  passes. The String layout specialization is still needed for runtime ABI parity.
- Preserve script completion values and finally completion, global validation,
  lexical TDZs, function declaration attributes, named-expression environments,
  lexical `this`, strictness, function names/lengths and source reflection.
- Native tier-ups/first calls run the catalog adapter over the wrapped function
  range. Equal layouts are imported only after comparison. Differences and
  synthetic scopes keep the native fallback and are reported with
  `FERROSCRIPT_LAZY_STATS=1`. This does **not** enforce exact equality for the
  incomplete catalog layouts.

## Guards and remaining work

The old preparation path remains for an unsupported root (including root native
islands and direct eval), contextual arrow creation, async/generator creation,
unoptimized function tables, and layout-recording mode. Eval/Function/module
preparation also retains its existing pipeline. Guards may add an oxc attempt
before the old path; unsupported-root performance needs the integration gate.

Interpreted parents continue using their bytecode environment layouts. Native
outer accesses use the general by-name boundary (`nested=false`), so the 24
storage differences and 5,032 synthetic/unmatched visits documented by the
catalog lane cannot become incorrect fixed-slot reads. No unused NONE placement
entry is retained per capture. This is compatible migration behavior, not the
requested completed catalog-owned layout contract.

The next step is to integrate stage 2b's complete layouts, retain/verify the
required native layout contract, and emit deferred borrowed-frame islands and
contextual creators instead of making their entire owning function native. In
particular, base.js's large bootstrap is now deferred native work: this receipt
measures preparation, not execution or first-call latency. Then remove the root,
eval and layout guards. Do not treat the current checkpoint as that deliverable.

## Cost model and measurement

Preparation owns the oxc arena/scoping only until emission finishes. It retains
source once through the existing registry and keeps descriptors/bytecode/recipes;
there are no retained AST/interner/Boa shells or native helper trees on this
path. Static identifier names are deduplicated as borrowed strings before UTF-16
encoding, avoiding one allocation per reference. Final data flattening still
copies segment bytes into the contiguous link payload. Initial units also retain
a small duplicate directory. There are no new global caches or unbounded pools.

One before/after sample per source/configuration with
`bench/tier0/prepare-measure.py`, CPU 10, cached runtime, frontend window only:

| Source/config | Before instructions | After instructions | Change | Before/after time |
|---|---:|---:|---:|---:|
| base.js CLI | 8.999 G | 1.383 G | -84.6% | 1.940 / 0.231 s |
| base.js Bowser | 9.003 G | 1.383 G | -84.6% | 1.778 / 0.221 s |
| dom-shim.js CLI | 102.98 M | 55.85 M | -45.8% | 14.59 / 8.78 ms |
| dom-shim.js Bowser | 102.89 M | 55.85 M | -45.7% | 25.89 / 17.68 ms |

These probes use the agent `test262` profile (opt-level 2, jawsm opt-level 0),
**not release**. They are not comparable to the prompt's release counts. Other
lanes were running; wall times are noisy, and these are single samples. The
probe was frozen before the final empty-capture cleanup and root-direct-eval
guard; the quoted effects belong to that feature build. The final cleanup's
additional saving is expected, not measured. Integrator lane-check measures the
final commit in release mode.

Remaining Bowser frontend phase counts (windows overlap):

| Phase | base.js | dom-shim.js |
|---|---:|---:|
| oxc parse | 348.95 M | 0.66 M |
| oxc semantic | 233.51 M | 0.40 M |
| function catalog | 316.69 M | 0.95 M |
| static-name collection/materialization | 129.19 M | 0.35 M |
| reachable body emission | 73.19 M | 0.65 M |
| direct setup/data placement | 27.74 M | 10.88 M |
| Boa parse/scopes, selection, native lowering | 0 | 0 |

Wasm link-record bytes: base.js 3,622,621 -> 719; dom-shim.js 12,187 -> 13,595
(+11.6%). Payload data is separate, so these are not total retained-memory
measurements. No resident-memory or runtime/first-call improvement is claimed.
Raw local receipt: `target/prep-no-boa/measure/results.json` (not committed).

## Validation and integration

The focused integration test covers initial scripts plus independent units in
two realms, at thresholds infinity and 2, interpreted captures, first-call native
children, strictness/name/source metadata and lexical this. The JS fixture is
`tests/js/tier0-direct-preparation.js`; it also runs in ordinary module mode.

Validation completed: two focused Rust integration tests pass (including cache
metadata round-trip and script completion/finally results); the three-fixture
threshold-2 corpus passes 6 cases with 33 interpreter entries and 18 compiles;
the new JS regression passes default and unoptimized. Both Test262 directories
pass all 793 variants / 442 files at threshold 2, first with the agent's fast
configuration and then with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.
`git diff --check` and `scripts/agents.py check --path .` pass. No checkpoint
or Zoo gate was run; those remain with the integrator.

Suggested lane-check Test262 directories: `language/expressions/function`,
`language/statements/variable`; also exercise `language/statements/try`,
`language/expressions/arrow-function` and global declaration/lexical fixtures.
