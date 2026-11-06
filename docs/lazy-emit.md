# Lazy emission / prep-no-boa convergence

Branch `agent/lazy-emit`; convergence parents `7932d592` and `69e0fa3d`.

The merge retains direct oxc preparation, class/object methods, regexp/template
and suspension recipes, batching/identity fixes, deferred creation plans and
shared immutable runtime lookups. `FunctionInput` keeps independent script and
plan controls. Combined unit cache identity: `tier0-direct-deferred-prep-wall-v61`.

The deferred eligibility scan now rejects `using` and `await using`, including
for-head declarations: these require resource cleanup that the range bytecode
emitter cannot supply. They use the ordinary eager eligibility/fallback path.
This fixes the false deferred eligibility behind the earlier using-in-for-head
first-call-body compilation regression.

## Convergence validation

Logs: `target/lazy-session/` (uncommitted).

- Library: 343 passed, 5 failed, 19 ignored. Failures are exactly the five known
  upstream failures listed in `docs/prep-no-boa.md`.
- Encode-checked linked corpus at inf and 2: 774 variants each; 770 pass,
  four failures: `class-constructor-locals.js` and `tier0-class-body-context.js`,
  each in both compiler configurations. Infinity: 5,915,960 interpreter entries,
  156 native compilations; threshold 2: 9,299 entries, 2,996 compilations.
- Encode-checked independent inf: 774 variants, 770 pass, same four failures.
- Encode-checked independent threshold 2: 774 variants, 770 pass, same four
  failures; no additional failures beyond the known class fixtures.

The inherited prep-no-boa infinity assertion forbids heat promotion and native
compilation of bytecode-backed bodies. It permits unsupported native-only
bodies and preparation helpers, including deferred `with`/resource script
contexts. This is weaker than literally zero native compilation. Restoring
this lane's old total-zero assertion produces 118 failures rather than four;
these include intentionally native-only fixture paths. The merged assertion
keeps the upstream bytecode-backed invariant, not a claim of total zero.
`using-in-for-head.js` uses one native preparation context and zero first-call
native bodies on the direct path.

## Cost and next step

The convergence itself adds no source copy, AST lifetime or cache. Deferred
symbolic bytecode caching remains bounded to 256 entries / 4 MiB. Direct
preparation still emits reachable bodies eagerly at this checkpoint.

Next: guarded lazy bytecode emission on the direct path, retaining child recipe
tables through placement and the correct eager bytecode fallback for contextual
bodies. Measure preparation and first execution separately; no performance
improvement is claimed for convergence alone.

Integrator Test262 directories: `language/expressions/function`,
`language/expressions/arrow-function`, `language/expressions/object`,
`language/expressions/class`, `language/statements/function`,
`language/statements/class`, `language/statements/using`.
