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

At base `55ca47bc`, agent test262 CLI, CPU 14 with both host measurement
locks held, three interleaved repetitions against the eager control and Zoo's
published QuickJS-NG: CodeLoad median **259 → 404** (QuickJS-NG 19,689).
For one Closure+jQuery pair minus a zero-eval driver, instructions fall
**7.715161G → 4.760167G** (-38.3%), least peak RSS **101.4 → 80.2 MiB**,
median minor faults **17,244 → 11,493**, and median process CPU **715.8 →
524.1 ms**. Caches are warm; the dynamic requests still miss. Whole timed runs
execute different iteration counts, so the fixed pair is the equivalent-work
memory comparison. These are matched agent-profile results; a release candidate
comparison is still required. Raw data: `target/zoo-native-lazy/chosen/measure.json`.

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
