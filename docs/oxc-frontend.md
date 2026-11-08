# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` first (`a73556ae`).
Scratch and receipts: `target/oxc-session52/`. Nothing pushed.

## Deliverable

Continue the contextual-eval migration: constructor-free eval classes whose
methods do not use private/super state now outline class setup directly from
the checked Oxc owner. Declarations, expressions, inferred-name variable
initializers and assignments keep the existing interpreter island ABI.
Methods retain their own interpreter counters, captures, source descriptors
and promotion behavior. This is a partial migration; Boa is still linked.

The outliner stops at maximal class/variable/assignment islands, so class
methods and closures inside those islands are lowered once by class setup.
Per-kind ordinal counters match bytecode planning. Declaration helpers reuse
the existing tier-0 binding initialization walker, now shared with the Oxc
outliner. No unit format or cache identity change.

Admission remains conservative: explicit constructors, instance/static fields,
static blocks, private names, async/generator or super-dependent methods, and resource declarations
containing anonymous-class initializers retain the compatibility path. Resource
registration needs the interpreter cleanup frame rather than a helper-local
resource stack. The supplied main also rejects the focused resource-class eval
with `Unsupported resource declaration scope`; this limitation is unchanged.

## Cost model

The affected operation is one dynamically compiled eval source, not each method
call. Accepted classes avoid the compatibility AST/interner/scope construction,
source wrapping, and secondary Oxc parsing used by the old helper outliner.
The existing arena and catalog stay borrowed during lowering. Extra helper
bookkeeping is a fixed 60-byte ordinal array (formerly 8 bytes) and binary searches in the
already-sorted request list. There are no new source copies, persistent caches,
runtime roots, or unbounded collections. Class setup still generates native
helper IR and Wasm; original source retention and promotion parsing remain.

Classic-script preparation does not enter this path. The prior session's
trivia change already recovered the measured preparation-instruction excess
against its supplied main; it did not reproduce or attribute the historical
`d2ea9b4b` regression. This session remeasures against the supplied main probe.

## Checks

Regression `tests/js/oxc-tiered-eval-classes.js` covers all four class island
forms, per-invocation captures, inferred and explicit names, accessors, computed
key order, default derived construction, nested closures, source reflection,
and direct-eval captures. It is guarded for ordinary whole-module execution.
The same source passes QuickJS-NG.

Final correctness checks:
- `--lib`: 456 passed, 22 ignored, zero failures.
- Whole-module regression: 2 optimizer variants pass.
- Oxc fallback assertions, linked threshold 2 and text encoding enabled:
  2 cases, 32 interpreter entries, 13 promotions, zero failures. Routing logs
  confirm the eval class factories use `tiered-eval=oxc`.
- Filtered linked and independent corpora pass at threshold 2 / infinity.
- Test262 direct + indirect eval: 454/454 variants pass at both settings.

Shipping-profile CLI also passes the complete regression at infinity with
Oxc fallback assertions, including class/method reflection.
Linked filtered corpus: 8 cases, 185 interpreter entries, 95 promotions, zero
failures. Independent filtered corpus: 8 cases, zero regressions, no unexpected
native compilation below threshold.

## Measurements

CPU 14 under the shared measurement lock; builds/tests finished first. Shipping
build uses the agent wrapper with test262 inheriting release, all packages at
opt-level 3 and ThinLTO. Reference binaries resolve to supplied main `52039e5e`;
worktree-local snapshots and SHA-256 receipts prevent moving-reference effects.
These comparisons include intervening trunk changes; they do not isolate this
class-helper increment.

Five interleaved Bowser preparation pairs, millions of user instructions:

| Source | Supplied main | Final | Change |
| --- | ---: | ---: | ---: |
| base.js | 895.594 | 885.256 | -1.15% |
| TypeScript | 1,351.754 | 1,345.733 | -0.45% |

The recovered instruction floor from the prior session is preserved. Classic
scripts do not execute the changed eval path; these are not class-helper wins.

Five interleaved cold-cache CLI runs of 30 distinct constructor-free eval class
factories at infinity (methods capture locals, expose accessors and return class
identity): 1,362.778M -> 1,288.167M user instructions (-5.47%), 913.200M ->
863.478M user cycles (-5.44%), median CPU 203.0 -> 193.6 ms (-4.63%). Process
minor faults 3,828 -> 3,743. Least RSS 44.4 -> 43.9 MiB is below the host noise
threshold; no resident-memory reduction is established. Avoided compatibility
parsing is the expected mechanism; this is a full supplied-main comparison.

Seven-run `vs-quickjs.py` final Bowser print(0): **31.5 MiB / 1,676 faults**,
versus QuickJS-NG **3.5 MiB / 259 faults**. Page wall: 0.167 versus 0.188 s;
RSS 65.2 versus 35.0 MiB. Separate paired `rss-measure.py` reference -> final:
print(0) 32,184 -> 32,176 KiB / 1,699 -> 1,670 faults; base 58,300 -> 61,288
KiB / 10,245 -> 10,151 faults; TypeScript 84,784 -> 84,692 KiB / 18,438 ->
18,022 faults. RSS differences are below 3 MiB; no RSS win is claimed.

ELF `.text*` bytes, supplied main -> final: probe 36,805,168 -> 36,450,544;
CLI 47,455,856 -> 46,860,864. Relative to the previous lane binaries, final
text is +27,776 probe / +28,448 CLI bytes; that comparison also includes the
merged trunk changes. Boa remains linked; no Boa code-size deletion is claimed.

Receipts: `prep-main/`, `eval-measure/`, `rss.json`, `vsq/`, `size-*.txt`,
`corpus-*.log`, `cli-inf.log`, and `test262-{unoptimized,optimized}.log`.
No checkpoint gates, full corpora, full Test262, runner/adapter edits, or
protected ledger changes.

Lane-check Test262: `language/eval-code/direct`, `language/eval-code/indirect`.

## Next

Extend Oxc eval descriptors to constructors/initializer hooks and inherited
private/super/lexical-this contexts, then delete the remaining eval shell and
Boa scope adapter. Shared JAWSM AST types and vendor/Cargo deletion follow.
Module loading, deferred native bodies, and the shared interner already have
Oxc/engine owners. Existing separate-eval template identity and pre-super
this-reading eval arrow limitations remain.
