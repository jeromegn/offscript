# Oxc frontend lane

Branch `agent/oxc-frontend`; starting head `2a813d7d`.

## Annex B global block bindings

Batch 144 rejected eight sloppy global-code variants, all passing in
`/data/ferro-agents/trunk-status.json`. Reproduced before the fix:

- `block-decl-global-block-scoping.js`
- `if-decl-else-decl-a-global-block-scoping.js`
- `if-decl-else-decl-b-global-block-scoping.js`
- `if-decl-else-stmt-global-block-scoping.js`
- `if-decl-no-else-global-block-scoping.js`
- `if-stmt-else-decl-global-block-scoping.js`
- `switch-case-global-block-scoping.js`
- `switch-dflt-global-block-scoping.js`

All are in `annexB/language/global-code`. Baseline: 145/153 pass.
Oxc can merge the block declaration into a root var symbol. The eager
compiler's non-global name proof then mistakes references to the block's
lexical cell for global references, including references in captured closures.

Eager script lowering now adds Annex B declaration names to the existing
non-global exclusion set, using the existing Annex B plan. Reads and writes
then use ordinary scope resolution for those names. Initialization and
copying keep the existing block-entry/declaration-site implementation.
This also preserves the lexical cell after the block exits.

`tests/js/oxc-global-block-functions.js` covers entry initialization, var
undefined before declaration evaluation, assignment before and after the copy,
closures that read/write the retained lexical binding, if and switch forms,
and skipped declarations.

## Cost and lifetime audit

One compile-time iteration over the existing Annex B plan extends an existing
name set; neither a new syntax walk nor a new retained table is required.
Only affected names lose the direct global lookup shortcut. Other identifiers
keep their existing fast path and lookup count. The set and plan are released
at the script boundary. No new guest allocation, host/Wasm crossing, source
copy, cache, runtime ABI or unit format change.

Expected cost is proportional to Annex B declarations during preparation and
ordinary scope-chain depth for affected identifier accesses at runtime.
Instructions, wall time, RSS, Zoo and output-size effects are unmeasured;
checkpoint measurements and gates belong to the integrator.

## Validation

Logs and comparison evidence are under `target/oxc-annex/`.

- Final Test262: **2695/2705** at each optimization setting, **zero regressions**
  against recorded main; global-code Annex B **153/153** at each setting.
- Ten remaining variants also fail on recorded main: both modes of
  Function's derived-return-val-realm and derived-this-uninitialized-realm,
  eval direct/new.target-arrow and direct/super-call-arrow, and try's
  completion-values.
- New JS regression: **2/2**, default and unoptimized.
- Two stable library runs: each **394 passed, 0 failed, 20 ignored**. The
  library tests exercise both compiler option sets internally.
- Whitespace check and `agents.py check --path . --base 2a813d7d` pass.
  The required default `agents.py check --path .` reports only the inherited
  integrator-owned `src/conformance.rs` difference; this fix does not edit it.

An earlier overlapping rebuild replaced a running library binary and caused
six subprocess/cache-test failures. The stable run above supersedes it.

Test262 directories for lane-check:

- `annexB/language`
- `language/statements/try`
- `language/eval-code`
- `built-ins/Function`
- `language/global-code`



## Stage 4 and next step

Interrupted stage 4 edits were not validated enough to commit as sound WIP.
Tracked edits are saved in `target/stage4-wip.patch`; untracked files are in
`target/stage4-untracked.tar`. Both remain local, outside the fix commit.
The archive includes `src/lazy/oxc.rs` and the lazy-closure JS regression.
Restoration: apply the patch and extract the archive, then validate lazy
selection/lowering and the independently linked path before committing.

Boa removal still has actual consumers: lazy selection/lowering, module lazy
fallback, detailed feature diagnostics, function probes, unsupported syntax,
caller-context fallbacks and interner/type APIs. Preserve these compatibility
paths until their replacements are proven.
