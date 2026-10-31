# Script-owned global lexical references

Recovered from `ef85d2c525cd8f70612711a394bf1a19f428c43e` and
`4ceac87c10df32d299f8333ace6e1a60565bf930` onto trunk `c1215076`.
The already merged global record readers (`61e8b7dd`) and writers
(`da62432e`) remain the baseline.

The translator records the canonical names of a script's own top-level
`let`, `const` and class declarations. The global-record pass leaves those
names on the existing runtime calls: they cannot supply a global object
property record. References to lexicals declared by other scripts retain
the existing guarded record path and runtime fallback. Class names already
take conservative scope lookup where their inner binding requires it.

## Cost and lifetime

The existing record path adds a failed record check to every lexical access.
Earlier instruction inspection estimated seven instructions per lexical read
and 21 per write. Avoiding that check also omits the per-name record/epoch
globals and helper functions. These are expected savings, not a new measured
runtime or resident-memory result. Compilation adds one bounded set per
translator, with one integer entry per declared global lexical and a set
lookup at each candidate rewrite. It adds no runtime allocation, conversion,
copy, host crossing or cache.

The unchanged runtime keeps at most 512 cached descriptor references per
realm. Program record globals can additionally keep one stale descriptor
and its value graph per cached name per module after invalidation until that
name refreshes or the module/store is released. The lexical exclusion avoids
creating these globals for known lexicals; it does not repair that existing
retention behavior. Epoch invalidation covers descriptor replacement,
deletion, freeze/seal, new lexical bindings and realm switches. In-place
descriptor values/flags are checked at each read/write.

## Recovered evidence

The original worktree's `target/test262-agent/gl-sel/report.json`, started
2026-10-31 05:29:48 UTC, completed an optimized selection of 5,751 files and
9,979 variants: 9,955 passed and 24 had existing runtime failures. Every
`(path, mode, engine)` status matches both `gw-sel` and `gs-sel`.
`gl-sample` completed 559 variants from 302 files, all passing, with every
status matching `gw-sample`.

Both reports record CLI SHA256
`544c4c0fab8367a4c80a1a4d2bc2e40497e50a347dcca69b6e0f9421103a2b97`.
The reports postdate the WIP commits but do not embed a source commit; that
association is temporal and by binary identity. The exact 309 Test262 path
arguments remain in `gl-sel/report.json` under `settings.path`. The sample
uses core/Annex B scopes, one file per group and seed
`ferroscript-test262-v1`. This lane has not adopted those old reports as new
shipping validation.

## Recovery regressions

- `global-record-attributes.js`: descriptor changes, legacy setters,
  preventExtensions, seal and freeze.
- `global-record-lexicals.js`: class TDZ/reassignment, separation from the
  global object's property, mutable let updates and const errors.
- `global-record-mutation.js`: descriptor replacement/deletion during an
  assignment RHS, strict errors, captured compound value and setter throws.
- `global-record-cross-script-{setup,shadow}.js`: independently runnable
  fixtures also evaluated consecutively by the REPL regression, checking
  warmed old readers/writers against later lexical declarations and TDZ.

## Recovery validation

On `4a7770c5`, the focused JavaScript selection passed all 28 cases from 14
scripts in both `default` and `unoptimized` compiler configurations:

```sh
FERROSCRIPT_JS_THREADS=2 FERROSCRIPT_JS_VARIANTS=default,unoptimized \
  scripts/agent-cargo.sh test --test js_regressions -- \
  global-record global-read global-lexical global-var global_descriptors
```

The relevant integration selection was:

```sh
scripts/agent-cargo.sh test --test global_tdz --test repl
```

Its first build found an existing stale `Request` initializer in
`tests/global_tdz.rs`. Commit `7b6c6ef0` supplies the current `module: false`
and empty `path` fields without changing the adapter or runner. All three
global TDZ tests then passed. REPL passed two tests but failed both the new
cross-script test and the existing state-retention test on undefined fresh
constructor-site imports (`repl::$fs_new_site_repl_1_0` and
`repl::$fs_new_site_repl_4_0`). These failures occur at linking, before the
lexical assertions can run. The new fixture retains its constructor/class
coverage; this lane makes no REPL runtime change. An integrator-owned
constructor-site repair is required before the full REPL target can pass.
Logs: `target/global-lexicals-integration.log` and the isolated rerun
`target/global-lexicals-repl.log`. The latter used:

```sh
scripts/agent-cargo.sh test --test repl -- \
  global_records_observe_lexicals_declared_by_later_cells
```

All wrapper commands above use these resource settings:

```sh
export FERROSCRIPT_AGENT_BUILD_SLOTS=1 CARGO_BUILD_JOBS=2
export FERROSCRIPT_AGENT_UNIT_SLOTS=1 RUST_TEST_THREADS=2
export FERROSCRIPT_AGENT_TEST_SLOTS=1 FERROSCRIPT_AGENT_TEST_JOBS=2
export FERROSCRIPT_AGENT_TEST_MEMORY_MAX=4G
```

`git diff --check` and `scripts/agents.py check --path . --base test262/trunk`
pass. Broad Test262 and the merge/performance gate belong to the integrator;
no new performance or resident-memory claim is made by this lane. New
Test262 validation has not run while the integrator's full baseline owns the
test slot.
