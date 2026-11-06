# Guarded oxc native lowering (stage 3b, lexical slice)

This is the first native lowering slice, with explicit Boa fallback; it is not
complete removal of Boa. Parent: `3114f752`. Stage-2 catalog-owned storage and
zero analyzer fallbacks remain in force on the compatibility path.

## Native compile boundary

`src/oxc_native.rs` parses a deferred function's existing source wrapper with
oxc, checks the entire supported grammar, builds the engine catalog from that
same AST/scoping, and lowers directly through `vendor/jawsm/src/oxc.rs`.
No Boa AST, structural collector, scope adapter or AST converter is constructed
for an accepted body. A guard rejection precedes translator mutation.

`units::compile_lazy_unit` tries this for tiered programs. Synchronous tier-ups,
`compile_background_tier_up` and first-call native functions share that entry.
The `agent/prep-no-boa` worktree's direct preparation still uses this entry; no
preparation code, serialized tables, runner, adapter or agent script changed.
The lane was read at its original branch head and again during its stage-2
merge. Keep the authoritative stage-2 `materialize_scopes` call on Boa fallback
when resolving its compile-boundary conflict.

The supported environment plan has simple identifier parameters, var hoisting,
and uncaptured let/const function, block and three-clause-loop bindings, with implicit/mapped arguments and
strictness supplied by the catalog. Outer cells use the existing Scope ABI and
binding pass. Own declarations, free-name metadata and catalog names retain the
existing global-read specialization; incomplete name metadata uses by-name
resolution. No new reference/escape analyzer runs.

Supported syntax includes ordinary functions, arrows and ordinary object/class
methods; primitives including lone-surrogate strings; var hoisting; lexical blocks; if/while/for; return/throw; regexp literals; arithmetic, comparisons,
bitwise/logical/conditional/sequence/unary expressions; ordinary calls up to six
arguments; property reads; identifier/named-property assignments and updates;
and computed writes with primitive literal keys. Strict ordinary returns retain
guarded self tail calls through conditional, sequence and logical expressions.
Calls honor both scalar and unoptimized JSArgs ABIs and receiver/evaluation order.

## Islands

Regexp literal plans are collected from the original owner's source with oxc.
The borrowed-frame helper uses a shared, source-neutral Wasm emitter. Complete
UTF-16 pattern/flag matching guards the transitional structural seam. Each helper
keeps a separate cached regexp record; evaluated objects/lastIndex remain fresh.
The old Boa collector still selects/outlines helpers and constructs their borrowed
frame. Other island kinds and unparsable contextual owners use Boa lowering.
This is direct regexp lowering, not complete oxc structural island construction.

`RegExp` is an arena-free plan usable by future direct preparation. Reusing plans
from the original tier-0 parse will remove the temporary owner reparse; the current
port deliberately leaves preparation ownership with the parallel lane.

## Stage 3b lexical slice

Direct lowering now predeclares body/block/for-head lexicals, preserving TDZ,
const writes, shadowing and per-entry initialization. The catalog guard still
rejects nested functions, eval and with, proving these new lexical cells cannot
escape. Uncaptured names use the existing compact renamed-key ABI and native
localization passes; no per-block or per-iteration Scope allocation is needed.
`arguments`, disabled lexical localization and exhausted key space use ordinary
Scope environments. Return/throw leave the function, so this grammar needs no
cleanup try regions. Property keys never use lexical renaming.

Local bindings named `undefined` now disable constant folding for that compile.
Regression: `tests/js/oxc-native-lexicals.js`. Focused encode-checked corpus
(lexical regression, prior native regression, tier0-lexical and lexical-fallback-
bindings): threshold 2, 8 cases, 24/28 body requests lowered, 2/4 islands; no
failures. Threshold inf on the new regression and tier0-lexical: 4 cases, no
failures or native compilations. New regression passes both ordinary-module
variants. Test262 `language/statements/let` and `language/statements/const`: all
558 variants pass at threshold 2 with each optimization setting.

Static guard: tests/js 2,299/4,271 (53.8%), base.js 7,792/15,451 (50.4%); island
ratios unchanged. Full executed corpus/base.js and performance measurements are
reserved for integrator lane-check; these focused counts are not full coverage.

## Cost and lifetime

Accepted tier-ups avoid Boa parsing, native environment collection/indexing and
catalog-to-Boa projection. They retain only final native IR; oxc AST, semantic
state, catalog, temporary name sets and regex plans die within the compile or
owner-outline call. No process cache, persistent AST or additional queue exists.
Direct results use a vector, not one tree allocation per accepted function.
Global/undefined reads keep their fast paths. Free-name decoding streams UTF-16
units into the final string without a temporary code-unit vector. Ordinary calls create a receiver
local only for member calls. Negative numeric literals fold at compile time;
discarded updates avoid postfix-result conversion. Owners with more than eight
regex plans use a temporary borrowed index to avoid quadratic matching. Var-only loops need no per-iteration Scope object.

Fallback bodies pay an extra oxc parse/support walk, and supported bodies pay one
semantic/catalog pass. Regexp outlining adds a bounded owner parse while the
legacy AST is live; nested-function regex plans are not materialized. This can
increase temporary peak memory. Runtime/code fixed costs, catalog vectors, IR
capacity, encoded output and parser scratch all still count. No RSS, instruction,
compile-time, Wasm-size or runtime-speed improvement is claimed here; lane-check
owns those gates. The expected saved work and remaining extra work above are not
measurements.

## Coverage and validation

`FERROSCRIPT_OXC_NATIVE_STATS=1` reports actual lowered tier-up/body requests and
islands as `total`, `oxc`, `boa` counts. Sum lines separately for each category;
islands are counted at outlining, tier-ups at lowering, before final encoding.
Full executed-corpus coverage is left to integrator lane-check under the binding
instruction not to run checkpoint gates here.

A focused ignored unit, `oxc_native::tests::coverage`, uses the production guard
without compiling or executing Wasm. It enumerates all explicit functions in
`tests/js` and optional `FERROSCRIPT_OXC_NATIVE_BASE`. Island eligibility enumerates
requests from bytecode-supported bodies, before reachability/selection. These
static ratios are distinct from threshold-2 execution-weighted request coverage.

Static eligibility (all explicit functions / all requested bytecode islands):

| Source | Native function guard | Regexp-island guard |
| --- | ---: | ---: |
| tests/js | 2,265 / 4,256 (53.2%) | 25 / 214 (11.7%) |
| base.js | 7,649 / 15,451 (49.5%) | 242 / 1,611 (15.0%) |

The seven-file focused corpus at threshold 2 (both optimization settings) lowered
72 / 108 requests through oxc (66.7%), and 6 / 48 islands through oxc (12.5%).
These are the measured executed-request counts for that selection, not the full
corpus or a browser execution of base.js.

- Check: `scripts/agent-cargo.sh check --lib` passes.
- Encode-checked focused corpus: 14 cases at each of thresholds 2 and inf, no
  failures; includes deep scalar/numeric/shared tail calls, catalog layouts and
  existing islands. Inf has zero native compilations.
- Test262 at threshold 2: selected while/addition directories, 167/167 passing
  with each optimization setting.
- Background installation with old closures/frames: passing, including mixed
  oxc/Boa batches (10/18 body requests lowered through oxc).
- New ordinary-module JS regression: passing in default and unoptimized modes.
- Static coverage audit, agent workflow check and whitespace check: passing.

Integrator Test262 selection: `language/statements/while`,
`language/expressions/addition`; broaden to `language/expressions/{assignment,
compound-assignment,logical-and,logical-or,coalesce-expression,call,function,
arrow-function}`, `language/statements/{for,return,throw}`, and
`built-ins/RegExp` for the island seam. Run lane-check with native stats enabled
to collect executed coverage. No checkpoint performance gates were run here.

## Remaining lowering and default mode

Next port captured lexical/iteration and parameter-copy environments, declaration
instantiation and nested function creation. Then patterns/default/rest parameters,
classes/super/private/constructors, arrays/objects/templates,
optional chains, spread/new/eval, switch/labels/break/continue, try/finally/with,
and async/generator/resource lowering. General computed references need one shared
ToPropertyKey plan. Remaining islands need direct borrowed-frame construction.
The Boa interner currently remains the shared native name-key encoder.

Tiering-off still uses Boa lowering. Extend the same oxc adapter and engine-owned
environment plans to script/module roots and native creation paths, then migrate
backend/dynamic/unit consumers. Remove the compatibility collector/indexer,
projection, wrappers and vendored Boa only after those consumers and the guarded
fallback are gone. Full-source recompilation should not acquire a second oxc AST
mirror or preserve two front ends permanently.
