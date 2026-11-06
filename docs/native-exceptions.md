# Tier 0: eliminate first-use native work across tests/js

Branch: `agent/native-exceptions`; base `bc1181fb`.

## Changes

- `3ad4bac9`: literal calls, `new` and `super` above 64 arguments fill one
  exact-sized JSArgs vector as expressions execute. Spread dispatch accepts
  that vector directly, while actual spreads retain their Array conversion.
  Removed the census/emitter's 255-argument rejection for calls and `new`.
  This also fixes `large-local-slots.js`: its many call arguments exhausted
  temporary registers, rather than requiring a larger local-slot frame.
- `75ae9734`: delete of static/computed super references executes in bytecode.
  Derived/lexical this is read before computed-key evaluation. The existing
  ReferenceError helper runs without key coercion or superclass lookup.
- `51d4628a`: the factory regression now expects exactly nine interpreter
  entries instead of five. Its BigInt generator child now interprets too;
  the test additionally requires zero native translation attempts. The commit
  message records the reason for the exact count change.

Unit cache identity: `tier0-delete-super-v82`.

## Cost and lifetime review

Previously, literal calls reserved one temporary register per argument and
copied register values into a JSArgs vector at dispatch. Wide calls now reserve
one vector register plus the bounded expression working set, perform one
allocation and write each argument into its final slot. No Array wrapper or
second argument-vector copy is added. Small calls keep their existing path.
Actual spread calls add one type test before their existing conversion.

The vector survives suspension through the existing frame register snapshot;
normal completion clears its register, and exception/frame unwinding clears
its roots. Argument-vector size remains proportional to source arity. The
existing register-table capacity limit is unchanged. There is no new cache,
queue or retained global root. Fixed runtime code grows by one helper and
three opcode handlers. RSS, runtime size and latency were not benchmarked;
reduced first-call compiler work and register pressure are expected benefits.

## Validation

Logs: `target/lane-session/` (uncommitted).

- Full independent corpus at infinity: 874 cases across both optimization
  settings; zero regressions and zero below-threshold native work. Assertions
  cover compilations, translation attempts, preparation contexts and bodies.
- Full linked corpus at threshold 2: 874 cases, zero failures; 4,646 native
  translation attempts and 12,018 interpreter entries.
- Full library: 368 passed, zero failed, 20 ignored.
- Wide-call whole-module regression: both compiler settings pass. It exercises
  65 and 600 arguments, Function.prototype.call, construction, super, spread
  suspension and literal-vector suspension. The literal-suspension interpreter
  check also passes independently at infinity in both settings.
- Test262 at infinity, unoptimized and optimized: 754/758 pass in each run.
  The four `call/tco-non-eval-{function-dynamic,function,global,with}.js`
  failures also fail with tiering off (RangeError: maximum call stack).
- Super-delete whole-module regression passes in both compiler settings.
- `scripts/agents.py check --path .` passed.

Test262 directories for lane-check/merge queue:

- `language/expressions/call`
- `language/expressions/new`
- `language/expressions/super`
- `language/expressions/delete`
- `language/statements/with`

## Risks and next step

Native fallback still exists for limits/constructs outside this corpus (for
example, very wide tagged templates). This change establishes zero first-use
native work for the full current tests/js corpus, not universal syntax coverage.
The integrator should run lane-check and performance gates; no checkpoint gate
or preparation/Zoo/RSS measurement was run in this session.
