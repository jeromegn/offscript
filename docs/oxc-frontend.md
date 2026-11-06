# Guarded oxc native lowering (stage 3b)

Parent: `dd76f227`. This lane extends direct lowering at the shared native compile
boundary; it does not edit preparation. Synchronous, background and first-call
compiles all use `units::compile_lazy_unit`. Guard rejection precedes IR mutation
and retains the catalog-owned Boa compatibility path.

## Supported environments and creation

`src/oxc_native.rs` parses the deferred wrapper with oxc, checks its full grammar,
and builds the engine catalog from the same AST/scoping. Accepted bodies create
no Boa AST, structural collector, scope adapter or second reference analyzer.

Direct lowering supports simple identifier parameters, mapped/implicit arguments,
var hoisting, let/const body/block bindings, three-clause lexical loops, nested
ordinary function expressions, arrows and body-level function declarations.
The grammar guard checks nested bodies too. Annex B block functions, dynamic
scope, contextual new.target/super/private names and suspension still fall back.

Catalog declaration positions determine captured lexical storage. Uncaptured
bindings use the existing compact renamed-key ABI and localization passes,
resetting TDZ on entry without per-block or per-iteration Scope allocations.
Captured bindings, `arguments`, disabled localization and exhausted compact key
space use normal Scope cells. Captured mutable for-heads copy into a sibling
Scope before the first test and each update, preserving initializer/body/update
closure identity. Empty and var-only loop heads do not copy cells.

Nested native bodies use catalog strictness/arguments facts and the existing
Function ABI, immutable self-name cells, inferred names, lexical-this binding,
nonconstructibility and source descriptors. Source sites consume catalog UTF-16
positions directly; no copied source or second position table is needed. Native
nested bodies are eager within an accepted parent, matching the compatibility
compiler. This does not make bytecode emission lazy.

Local bindings named `undefined` disable constant folding for that compile.
Property names always retain their original keys, independent of lexical renames.
The supported abrupt grammar needs no scope-cleanup try region around blocks or
loops: return/throw leave the function. Named-expression creation retains its
existing general name-environment helper.

## Other syntax and islands

The stage-3a grammar remains: ordinary methods; primitive/lone-surrogate/regexp
literals; if/while/for; return/throw; arithmetic/comparisons/bitwise/logical/
conditional/sequence/unary expressions; ordinary calls up to six arguments;
property reads; identifier/named-property assignments and updates; computed
writes with primitive literal keys. Calls preserve receiver and evaluation order
under scalar and JSArgs ABIs. Strict ordinary returns retain guarded tail calls.

Regexp islands use oxc literal plans plus a shared source-neutral emitter.
Original-owner pattern/flags are matched in full UTF-16 at the transitional Boa
structural seam. Helpers keep separate cached regexp records; evaluated objects
and lastIndex remain fresh. Other island kinds retain Boa construction/lowering.
More than eight plans use a temporary borrowed index instead of quadratic matching.

## Cost and lifetime

Accepted compiles avoid Boa parsing, native environment collection/indexing and
catalog-to-Boa projection. Rejected compiles still pay an oxc parse/support walk;
accepted ones pay one semantic/catalog pass. Native nested bodies are checked
recursively, so deeply nested functions retain recursive traversal cost.

Only final IR and source descriptors survive compilation. Nested plans contain
scalar facts/interned names, and capture membership uses declaration offsets,
not names (unrelated shadowed bindings keep their fast path). Both temporary
collections are restored/dropped at the root compile boundary; no AST pointer,
process cache, queue or source copy is added. Their bounds are the current
function subtree. Captured loop copies clear temporary anyref locals after use.

Global/undefined reads retain specialization; missing outer-name metadata uses
by-name resolution. No new Scope allocation is added to previously eligible
var-only functions. Captured lexical frames and eager native children remain
real runtime/code costs. Temporary vectors, Scope entries/capacity, encoded IR,
parser arenas, descriptors and fixed code/runtime costs must all be counted.
No RSS, instruction, Wasm-size or runtime-speed improvement is claimed; checkpoint
performance measurements belong to integrator lane-check.

## Validation and coverage

New regressions: `tests/js/oxc-native-lexicals.js` and
`tests/js/oxc-native-closures.js`. The latter covers old closures across tier-up,
mutable/const/block captures, per-iteration initializer/body/update cells,
declaration hoisting, mapped arguments captured by arrows, nested lexical this,
self names, inferred names, constructibility, source/arity and TDZ after return.

`FERROSCRIPT_OXC_NATIVE_STATS=1` counts actual root body requests and outlining
requests as total/oxc/boa. Nested native bodies compiled inside one parent are
not additional tier-up requests. Counts depend on native cache misses. The
ignored `oxc_native::tests::coverage` audit uses the production guard without
executing Wasm; these static counts are not execution-weighted coverage.

Lexical-only checkpoint: tests/js 2,299/4,271 (53.8%); base.js 7,792/15,451
(50.4%). Islands unchanged at 25/214 and 242/1,611. Focused four-file threshold-2
corpus: 8 cases, 24/28 actual body requests and 2/4 islands through oxc; no
failures. Inf selection: 4 cases, no native compilation or failures. The lexical
regression passes both ordinary-module variants. Test262 let/const directories:
558/558 variants at threshold 2 with each optimization setting.

Closure checkpoint: tests/js 2,453/4,306 (57.0%); base.js 8,160/15,451 (52.8%).
Island ratios remain unchanged. Three-file focused corpus (new regressions plus
lexical-environments), threshold 2: 6 cases, 122/144 body requests through oxc,
0/20 islands; no failures. Same selection at inf: 6 cases, no compilations or
failures. Five existing regressions (oxc-catalog-layouts, lazy-installed-closures,
lexical-fallback-bindings, oxc-native-lowering, tier0-lexical), threshold 2:
10 cases, 66/84 body requests and 2/6 islands through oxc; no failures. Every
corpus run checks both optimization settings and text encoding. Both new tests
pass both ordinary-module variants (4/4). Test262 block-scope and arrow-function:
930/930 variants at threshold 2 with each optimization setting. Agent workflow
and whitespace checks pass. Logs live under `target/oxc-stage3b-*` (untracked).

Full tests/js coverage at inf/2, ordinary modules, base.js executed/fallback
counts, Zoo and preparation comparisons are reserved for integrator lane-check
under the instruction not to run checkpoint gates here. Enable native stats.

Integrator Test262 selection: `language/statements/{let,const,for}`,
`language/block-scope`, `language/expressions/{arrow-function,function}`,
`language/statements/function`, and `built-ins/RegExp`.

## Remaining stages

Next: destructuring/default/rest parameters and parameter-copy environments;
then classes/fields/private/super/constructors; then generator/async suspension;
then remaining expression/statement and borrowed-frame island kinds. Dynamic
scope, Annex B block declarations, arrays/objects/templates, optional chains,
spread/new/eval, switch/labels/break/continue and try/finally still need direct
lowering. General computed writes need one shared ToPropertyKey plan.

Tiering-off still uses Boa. Script/module roots, dynamic creation paths and
remaining backend/unit consumers must migrate before removing the compatibility
collector/projection/wrappers and vendored Boa. The shared native name-key encoder
also still uses the Boa interner. Stage 3b is incomplete; tiered mode still calls
Boa for the guarded fallback and non-regexp structural islands. Coordinate direct
preparation/first-use points with agent/prep-no-boa; do not edit preparation here.
