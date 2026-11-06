# oxc native frontend: stage 3d in progress

Parent: `7b687209` (stage 3c). Stage 3d is not complete: tiered compilation
still falls back to Boa. Preparation is owned by prep-no-boa and unchanged.
Synchronous, background and first-call promotion use `units::compile_lazy_unit`.

## Constructor caches (first stable step)

Oxc `new` now uses the same per-site NewSite setup as Boa native lowering.
The shared emitter checks constructibility, defers receiver allocation for
Proxy/derived constructors, uses the inline immutable-prototype class hit,
and delegates mutable prototypes/cache misses to `fs_new_instance`.
Arguments run before prototype lookup, including mutations made by arguments.
Constructor result handling and new.target metadata follow the existing ABI.
Calls with up to six arguments use the scalar ABI when enabled; larger calls
use one fixed JSArgs allocation, filled by a bulk array instruction.

`tests/js/oxc-native-construction.js` repeatedly exercises polymorphic sites,
prototype assignment/redefinition/non-object values, class/derived/bound/Proxy
constructors, explicit object returns, new.target, nested construction, six and
eight arguments, non-constructors with argument effects, and yielding arguments.

### Cost and lifetime

Previously each oxc construction allocated JSArgs and constructor metadata and
performed general prototype lookup. The cache amortizes metadata per site and
constructor identity; eligible small calls avoid the frontend JSArgs allocation.
The class hit performs constructor comparison, receiver allocation and prototype
installation directly. Ordinary mutable prototypes retain record validation.
These are code-path expectations, not measured speed/RSS claims.

Each site adds one nullable mutable Wasm global, allocated as NewSite only when
an ordinary construction first reaches it. Each NewSite retains one constructor,
metadata/prototype/property record/map, bounded by emitted sites, for the unit's
lifetime; it has no growing history. Derived/Proxy-only sites allocate no NewSite.
Oxc uses distinct locals for overlapping constructions and suspended arguments;
completed construction roots are cleared from coroutine snapshots. Ordinary
functions retain the compact no-cleanup path. More locals/code and per-site
retention trade against fewer recurring allocations. Zoo, compile time, output
size and resident memory remain for integrator measurement.

## Validation and coverage

Focused threshold-2 constructor regression: both optimization settings, 28 native
requests, all oxc, no failures. Encode-checked selection (construction regression,
oxc-native-literals, construction-site-cache): six cases, 78 native requests,
74 oxc / 4 Boa; 0/2 oxc islands, zero failures. Construction regression also
passes as an ordinary unoptimized module. Test262 `language/expressions/new`:
118/118 variants, both optimization settings at threshold 2.
Logs: `target/oxc-stage3d/`.

Static audit uses the production guard, without executing Wasm:

| Source | Accepted bodies | Accepted islands |
|---|---:|---:|
| tests/js | 3,860/4,458 (86.6%) | 25/221 |
| YouTube base.js | 11,729/15,451 (75.9%) | 242/1,611 |

Remaining static ineligible counts: tests/js 598 bodies / 196 islands; base.js
3,722 bodies / 1,369 islands. This step changes no eligibility rules; the new
regression adds 14 accepted bodies. Actual full-corpus executed/fallback counts,
base.js load, Zoo and preparation measurements remain for lane-check.
`FERROSCRIPT_OXC_NATIVE_STATS=1` reports actual native cache-miss requests and
identifies each fallback (body ID, script, byte span and kind; island owner,
kind and ordinal). `FERROSCRIPT_OXC_NATIVE_STATS=assert` fails at the first
fallback. Use a cold native cache, e.g. a fresh `FERROSCRIPT_CACHE_DIR` inside
this worktree; cache replays do not invoke either frontend or increment their
compiler counters. This assertion covers these native body/island boundaries,
not Boa use elsewhere in preparation.

The encode-checked cold-cache construction selection also passes with `assert`:
28 oxc requests, zero fallbacks. A deliberate negative check against
oxc-native-literals rejects owner 2, island kind 2, ordinal 0, as expected.
The static audit now prints island counts by numeric kind. Exact remaining
islands in that audit (all non-regexp kinds still use Boa):

| Kind | Construct | tests/js | base.js |
|---|---|---:|---:|
| 1 | Class expression | 20 | 13 |
| 2 | Object with methods/accessors/class values | 60 | 16 |
| 6 | Generator/async creation expression | 7 | 151 |
| 7 | Class declaration | 37 | 0 |
| 8 | Generator/async declaration | 20 | 0 |
| 12 | Variable list with anonymous class initializer | 34 | 1,095 |
| 13 | Assignment of anonymous class | 1 | 91 |
| 14 | Tagged template site | 17 | 3 |

## Remaining work and integrator selection

Next, in requested order: structural islands (the previous four-regression
selection had 14, all Boa), derived-constructor arrow cells, nested-body
laziness, then coverage. Whole-body guard exclusions still include assignment
destructuring, optional chains, call/construct spread, class creation,
dynamic scope, Annex B, switch/labels/break/continue and try/finally. General
computed writes need once-only ToPropertyKey planning. Lexical new.target
arrows also retain the general path. Native children are still emitted eagerly;
lazy child descriptors need lazy IDs and child-to-program indexes.

Existing stage-3c support includes recursive binding patterns/defaults/rest,
base/derived constructor bodies, super/private operations, async/generator
suspension, object/array/template literals and ordinary closures/environments.
Tiering-off, script/module roots, dynamic native consumers and name interning
still use Boa; this lane has not deleted those dependencies.

Integrator Test262 selection for this step: `language/expressions/new`,
`language/expressions/new.target`, `language/expressions/class`,
`built-ins/Proxy/construct`, and `built-ins/Function/prototype/bind`.
Run lane-check for the full encode-checked corpus, both js_regressions variants,
Zoo and YouTube preparation; no checkpoint gates were run in this lane.
