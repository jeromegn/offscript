# Native lazy eval experiment

`FERROSCRIPT_LAZY_EVAL=1` defers eligible function bodies in direct and indirect
`eval`. It does not enable interpretation or change the default execution policy.
The flag is read once per process. The eval root and immediately invoked
function expressions compile eagerly;
first calls compile their deferred native batches through the existing quick
compiler. Ordinary source programs retain their selected compilation policy.

For the CodeLoad experiment, use both settings:

```sh
FERROSCRIPT_LAZY_EVAL=1 FERROSCRIPT_LAZY_BATCH_BYTES=1 \
  target/test262/ferroscript run path/to/code-load.js
```

The byte budget reuses the ordinary lazy batching control. One byte gives each
selected function its own batch; an individual function can exceed the budget.
Without that control the existing 64 KiB policy applies. Larger batches can
compile enough unused siblings to cancel the saving. First-call latency is an
explicit tradeoff. Measurements and the all-17-score comparison belong in
[zoo-perf.md](zoo-perf.md).

## Measured CodeLoad result

Release CLI at `06762ea7`, one compiler/Rayon thread, a precompiled runtime:
for a fixed Closure+jQuery pair minus a zero-eval driver, instructions fall
**5.187979G → 3.452903G** (-33.44%), least peak RSS **98.0 → 76.0 MiB**,
and median minor faults **17,385 → 11,141**. Three interleaved repetitions,
CPU 24; no unquiet wall-time claim. The frozen release main probe `8b7618cf`
measures 5.236174G instructions. See [zoo-eval-release.md](zoo-eval-release.md).

Under the CPU-14 measurement locks, CodeLoad scores are **364 → 524**
(QuickJS-NG 19,648). Five-run first-use medians move eval creation of an unused
350-operation body from **37 to 10 ms**, adding **29 ms** at first call.
Function constructors stay eager. Full score ranges, all 17 scores, the
additional frozen-function hasher improvement and current tiered losses are
recorded in [zoo-perf.md](zoo-perf.md). These are measurements, not a default
policy recommendation.

## Scope and compatibility

Selection reuses the ordinary native lazy selector. Eval captures include all
outer names, including unresolved global names, and resolve through the eval
environment. The classic-script global-name optimization is disabled. Each
creation still produces a fresh closure; native installation heals that closure
using the existing code-table protocol.

Static names from every body are placed before eval returns. Deferring that
work until first call would allow an application map to intern a key under a
map-local identity before native code starts using its canonical identity.
Name collection uses the already checked Oxc owner, without reparsing source.

The existing eager path handles eval inside `with`, caller-private contexts,
and bodies excluded by ordinary lazy selection: direct eval or `with` inside
the body, generators/async functions, classes and `super`, and arrows requiring
lexical `new.target`. Supported siblings can still be deferred. Function
constructors remain eager: reparsing their display source would introduce an
`anonymous` self binding, while using their parsed source loses the required
`anonymous` text in reflection. Solving that needs a separate source mapping.

Tiered dynamic compilation takes precedence when its threshold is enabled.
Configurations without function tables keep the eager path. Existing dynamic
linker limitations remain, including canonical names already interned by a map
before eval starts; the eager baseline also rejects those cases.
Repeated identical eval source also shares tagged-template objects in both
modes, unlike QuickJS-NG; this existing dynamic-cache issue remains separate
from native deferral. The regression checks stability within one function site.

## Ownership and validation

There is no new queue or per-store cache. The existing dynamic namespace owns
source and descriptors, and its retained weight includes the lazy program.
The existing release census protects native code, live closures and reflected
source, then drops unused namespaces and promoted modules together. One live function can retain its eval's complete source. Canonical name data
retains the same lifetime as other dynamic units. First use adds a
host crossing, a batch parse/lower, native compilation and linking.

`tests/js/native-lazy-eval.js` checks closure mutation and isolation, eager-IIFE
children, eval declarations, lexical initialization, strictness, lexical `this`
and arguments, reflection, fresh identity, methods/accessors, recursion,
exception identity, declaration rebinding, named-expression self binding,
Unicode source positions, delayed key canonicalization,
Function/class/with fallbacks and live closures after release. Direct eval
syntax lives in dynamically loaded strings so the whole-module regression
configuration can run without a dynamic compiler.

Run that fixture through the CLI with the flag and with both one-function and
64 KiB batches. The ordinary regression runner covers the guarded whole-module
forms. Relevant Test262 directories are `language/eval-code/direct`,
`language/eval-code/indirect` and `built-ins/Function` (constructor fallback).
