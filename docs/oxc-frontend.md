# Oxc native tier-up closure

Branch `agent/oxc-frontend`, based on `60f99dba` (session 19).
Preparation recipes, tier-0 bytecode emission, runtime helpers and unit formats
are unchanged. This closes native lowering paths; it does not delete Boa from
preparation or from the ordinary eager compiler.

## Changes

- `167d6c0c`: eager non-leaf functions/arrows share the owner's oxc catalog
  plans, capture positions and source sites. Leaf-only owners keep their old
  seam. The callback is installed for initial/dynamic units and promotions.
- `b48eb3d1`: direct eval uses the existing runtime ABI, including variable
  environments, parameter contexts, argument mapping and lexical new.target.
  Dynamic scopes suppress global/undefined shortcuts and retain captured cells.
- `58589e99`: native synchronous/asynchronous for-of uses the fused iterator
  step and existing close helpers. Preserve head TDZ, per-iteration captures,
  labelled exits and throw precedence; clear completed iterator/value roots.
- `3e6ba514`: block functions initialize at lexical block entry; eligible
  Annex B copies occur at their declaration. Preserve duplicate declarations,
  parameter/arguments conflicts and enclosing lexical conflicts. Script vars
  instantiate at the root before nested lexical blocks execute.
- `bd509ed5`: with uses existing object-environment rewriting and receiver
  helpers. Computed destructuring keys precede target lookup; array targets
  resolve before iterator stepping. Retain references across default evaluation.
- Final closure: spread calls/new, private/super optional chains, optional
  deletion, destructuring assignments, and three-clause using/await-using heads.
  Preserve grouped receivers, property-key order, original assignment results,
  initializer names before static execution, resource disposal and iterator close.
  Spread self-tail calls retain the identity guard; direct-eval tail positions
  return. Private writes discard the helper's otherwise stray result.

## Cost and ownership

Native metadata, syntax and declaration sets die with a compilation. There are
no new runtime caches, queues or retained request roots. The metadata callback
adds one function pointer to translators. It reuses the outliner's parsed owner;
semantic/catalog work is materialized only for children needing the general seam.
Unused owner source plans and repeated owner placeholders are avoided.

Direct-eval and Annex B detection share one scan. Eval context flags propagate
only through arrows: an ordinary nested eval does not force its creator to
allocate mapped arguments or a lexical this/new.target cell. Outer bindings
still keep the Scope storage needed for dynamic lookup. Ordinary loop heads retain
simple reference lowering, scalar calls retain their existing path, and ordinary
for loops gain no resource stack or protected region. Captured lexical heads
allocate the required environments. Iterator/resource protection is confined to
operations whose abrupt completions require cleanup. Object-rest exclusion arrays
are created only for rest patterns. Computed class property names use the existing
key local, without creating another Scope. Completed argument, iterator, key and
pattern roots are cleared; exceptional straight-line pattern locals remain bounded
by their function frame, as in the existing binding-pattern emitter.

Expected benefit: fewer Boa lowerings and no duplicate frontend work per eager
child subtree. No speedup or resident-memory reduction is inferred from counters.
Zoo, release compilation/output size and page preparation measurements belong to
lane-check; no checkpoint gate or Zoo measurements were run in this session.
The requested absolute diagnostics use the wrapper's **test262 profile** (host
opt-level 2, jawsm opt-level 0), not release: `.text` **57,746,192 bytes**;
GNU size's text total **86,152,114 bytes**. Cached tiered `print(0)` peak RSS is
**33,256 KiB median**, range **32,792–33,292 KiB** over three new processes,
with both runtime and unit caches warm under `target/oxc-close/runtime-cache`.
These include process/runtime live memory but exclude cold runtime compilation;
there is no matched-baseline reduction claim (`binary-*.log`, `print0-head-*`).

## Validation

Logs are under `target/oxc-close/` and are not committed. All Rust builds/tests
and Test262 runs use the agent wrappers.

- Final full threshold-2 native assertion corpus: **886 variants, 4405 oxc /
  0 Boa native requests, 9 oxc / 0 Boa eager children and 91 oxc / 0 Boa
  islands**, no failures (`final4-assert.log`). Both default and unoptimized
  configurations pass. Earlier complete runs also passed before the lifetime
  and eval-context cost audit.
- Actual binary/text encoding comparison plus `STATS=assert`, threshold 2:
  **42 variants, 256 oxc / 0 Boa promotions, 7 oxc / 0 Boa eager children**,
  no failures (`checked-selection.log`). Includes all changed paths and the
  former native-islands/statement-islands output mismatches.
- Checked independent corpus at threshold inf: **12 variants, no regressions**;
  6 first-use native context requests and 1 eager child, all oxc. The test's
  no-native-body-compilation-below-threshold invariant passes
  (`checked-independent.log`).
- Final destructuring-reference lifetime cleanup, actual encoding comparison:
  **12 variants, 101 oxc / 0 Boa native requests and 1 oxc / 0 Boa eager child**,
  no failures (`checked-assignment-final.log`). Precise eval-context flags:
  **24 variants, 52 oxc / 0 Boa requests**, actual encoder comparison and no
  failures (`checked-eval-final.log`).
- New ordinary whole-module fixtures: 10/10 initial passing variants plus the
  corrected direct-eval fixture 2/2 (`ordinary-new.log`, `ordinary-eval-final.log`).
  Raw direct-eval syntax is inside a guarded source string.
- Final Test262 direct eval + for-of: **1775/1778** at both settings
  (`final-test262.log`, `final-test262-optimized.log`). Both `new.target-arrow.js`
  variants reproduce on the starting binary (direct directory **334/336**).
  The await-using module fresh-binding case fails during module resolution and
  also reproduces at threshold 0 (`using-module-threshold0.log`).
- Early commands accidentally set an unused encode-check variable. Their
  statistics are valid, but their commit-message encoding labels are superseded
  by the actual `FERROSCRIPT_CHECK_ENCODE=1` receipts above.
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Integrator selection and remaining work

Test262 directories: `language/eval-code/direct`, `language/statements/for-of`,
`annexB/language/function-code`, `annexB/language/statements/if`,
`language/statements/with`, `language/expressions/optional-chaining`.

Run lane-check, particularly Zoo (splay/raytrace/richards/deltablue), preparation
and output size. General native guards and the ordinary Boa compiler still exist;
zero executed corpus fallbacks do not establish conformance for every syntax form.
Preparation still has transitional Boa syntax/scopes. Broader deletion belongs to
the preparation/front-end migration, not this native-emission lane.
