# Arrow functions as observed call targets

Call-target feedback (`docs/direct-calls-round2.md`,
`docs/script-call-feedback.md`) never produced a direct call to an arrow
function. Three places kept it that way:

- **Tier-up batches** dropped every site whose observed target was an arrow
  (`units.rs`, where the batch's feedback is resolved), because the guard for
  such sites would fail on every call.
- **The repeat-load history** recorded only declarations, function
  expressions and methods as targets (`call_feedback::snapshot_calls`).
- **The whole-script compiler** gives every observed target the receiver
  guard, which rejects a function carrying its own receiver.

The reason is one bit. Creating an arrow calls `bind_this`, which stores the
enclosing `this` in the Function and sets bit 31 of `Function.builtin`; the
call frontends substitute that receiver for whatever the site passes. A
direct call passes the site's receiver, so it is wrong for an arrow that
reads `this`, and the receiver guard (`builtin < 0` is a miss) is how a site
finds out. But `bind_this` runs for *every* arrow, including the large
majority that never mention `this`.

## The change

A body that never reads its receiver parameter runs the same whatever the
site passes (`Facts::reads_receiver`, the fact that already decides whether a
sloppy function converts its receiver, and that
`inferred_binding_targets` uses for `const f = () => …`). For an observed
target:

- its body does not read the receiver: no receiver guard, in batches and in
  whole scripts. An arrow is then a target like any other function, and an
  ordinary function loses a test that always passed;
- its body reads the receiver and it is an arrow: the site is left alone
  rather than given a guard that cannot pass. A batch knows the kind from the
  program; a whole script recognises its own arrows by the `bind_this` (or
  `bind_derived_this_cell`) after their creation (`arrow_codes`). That
  recognition is a hint: missing one costs the old guard, not correctness;
- otherwise as before.

The history now records arrow targets, and a batch keeps the sites whose
arrow is compiled in the same batch. Lexical `arguments`, `new.target` and
`super` need no rule of their own: an arrow using them reads the creation
scope or the protocol's globals, and a body that observes the protocol is
not marked plain, so it was never a candidate.

The other users of bit 31 (promise resolving functions, await
continuations) are built-ins and continuation bodies that read their
receiver. `Function.prototype.bind` does not use the bit.

## What is still not covered

- **An arrow promoted in an earlier batch.** Its body is not in the caller's
  batch, so whether it reads its receiver is not known there; the published
  entry (`compiled_call_targets`) would have to carry that fact.
- **Any target whose batch is still compiling** when the caller's batch is
  dispatched ("outside_uncompiled" in `FERROSCRIPT_TIER_STATS`). With the
  managed workers a caller and the callee its loop made hot usually cross the
  threshold within the same turn, in different batches. On a four-site
  kernel (a closure, a class method, a callback and a stored function, each
  called from its own loop) the callees went into the first batch and the
  callers into the next two; every observed target was outside its caller's
  batch, two of the four in a batch not yet published and two arrows, and
  the callers compiled no direct call at all. Repeat loads do not have the
  problem (one unit); a first visit does.
- **A strict method called from sloppy code** (every `class` method called
  from a sloppy function). The method is plain but not strictness-agnostic,
  because the runtime's property reads and arithmetic can dispatch a call and
  so count as users of the strictness context
  (`call_protocol::runtime_effects` exports readers and dispatchers as one
  set). The site keeps the generic frontend, which switches strictness inside
  a try region: 639 against 447 instructions per call of
  `va.dot(vb)` (`dot(o) { return this.x * o.x + this.y * o.y; }`), measured
  by adding `"use strict"` to the caller. Splitting the manifest's set into
  functions that read `global_strict_mode` for semantics and functions that
  only dispatch would let such methods take the direct call.

## Measurements

`test262`-profile build, user instructions.

**Repeat-load path** (`revcallfb_kernel_instructions`, one million calls
through a site trained in tier 0, whole-script compile with and without the
call table, on the page thread):

| Kernel | Plain | With the table | Change |
| --- | ---: | ---: | ---: |
| function passed as a callback (existing) | 1,909.7 M | 1,744.7 M | -8.6% |
| function stored as a method (existing) | 1,969.7 M | 1,806.7 M | -8.3% |
| arrow closure passed as a callback | 1,980.6 M | 1,772.6 M | -10.5% |
| arrow stored as a method | 1,973.6 M | 1,809.7 M | -8.3% |

Before this change the two arrow rows recorded no site and compiled to the
plain code. The trained units grow by 254 and 211 bytes (one guard and one
inlined leaf or direct call).

**Tier-up batches** (CLI, `FERROSCRIPT_TIER_THRESHOLD=1000`, managed
workers). `run(x) { return addK(x) + table.twice(x) + 1; }` with
`addK = ((k) => (a) => a + k)(3)` and `table.twice = (x) => x * 2`, called
two million times from a promoted loop; caller and both arrows cross the
threshold together and share a batch:

| | Instructions per call of `run` | Call census of the batch |
| --- | ---: | --- |
| `8d8d3f05` | 874 | 2 candidates, 0 direct |
| branch | 615 (-29.6%) | 2 candidates, 2 direct from feedback, 1 inlined |
| eager compile, no feedback, branch | 695 | |

Zoo and the static kernels are unchanged by this part: they compile without
call feedback.

## Tests

- `tests/js/arrow-direct-calls.js` (`.stdout`): closures at named, parameter
  and method sites; two closures of one arrow; other functions and built-ins
  at an arrow's site; arrows reading `this` through a property, a parameter,
  `call` and `apply`; lexical `arguments`, `new.target`, `super` and a
  derived constructor's `this`; mixed strictness; a throwing arrow's stack;
  generator and async callers.
- `tests/js/revcallfb-arrows.js` (`.stdout`) with
  `dynamic::background::tests::revcallfb_arrows_differential`: thirteen
  callees trained in turn at six call forms, compiled with the history and
  with the call table alone, then every recorded site nominated to every
  known span, against the plain compile.
