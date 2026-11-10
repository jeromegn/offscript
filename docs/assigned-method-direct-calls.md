# Direct calls for assigned and literal methods

`call_protocol::direct_calls` calls a marked function's scalar body directly
when the callee was read through a name that one function in the unit has,
behind a guard on the value read (`fs_direct_target`, or
`fs_local_method_target` for method reads). Candidates were function
declarations and class methods. `direct_method_targets` now also takes the
functions created by `receiver.name = function () {}`,
`{ name: function () {} }` and `{ name() {} }`, keyed by the property name.

The name is a hint: the guard checks the code index, flags, realm and
strictness of the function actually read, and any other value takes the
ordinary call. A name that two functions in the unit have is not a candidate,
and a method whose strictness differs from its caller's is skipped unless it
is strictness-agnostic, as before. `FERROSCRIPT_ASSIGNED_METHODS=0` turns the
new candidates off.

## Measured (release, linked units, main bf433201 against this change)

Instructions per method call over an empty loop: prototype method 320 → 282,
method returning a constant 254 → 192, literal method 235 → 171.

| Workload | Instructions |
| --- | ---: |
| zoo-deltablue | −4.3% |
| zoo-richards | −3.8% |
| app-eventloop | −1.9% |
| tooling-acorn | −1.6% |
| zoo-raytrace | −0.5% |
| babel-parser, app-classes, app-objects, app-vdom, app-functional, app-templating, earley-boyer | 0% |

Unit Wasm grows 3.6% (richards), 4.6% (deltablue) and 4.7% (acorn): each
direct site keeps the ordinary call as its fallback.

Checks: js_regressions 666 (new `tests/js/assigned-method-direct-calls.js`,
output from Node), `--lib` 477, tier 0 corpus at threshold 2 and the
independent-unit corpus (1,332 cases each, 0 failures).

## Remaining cost

A method call is still about 190 instructions over a plain call's 94:
`fs_read_method_at` is about 70 on a cache hit and the guard follows it.
Names with several definitions (richards' `run`, deltablue's `execute`) get
no direct call.

## Tried and dropped: a unit-local method read entry

A unit-local `fs_unit_method_at` with the runtime entry's direct-holder hits
(a plain compact receiver whose direct prototype holds the method, as a
dictionary entry or at the recorded compact shape), tail-calling
`fs_read_method_at` otherwise, used by the small functions that already get
`fs_unit_read_at`. A prototype method call went 282 → 268 instructions in a
micro-loop, but workloads got worse: richards −1.6%, deltablue +1.4%,
babel-parser +2.0%, app-classes +1.2%, raytrace +1.1%, acorn +0.1%
(geometric mean of nine +0.6%). The entry is about 40 Wasm instructions, and
inlining it displaces the inlining of other callees, as the same experiment
on the property read entry found (docs/property-sites.md).

The hit itself is long because a shape does not determine the prototype: it
checks the receiver's shape, loads the prototype, checks the holder's shape
or entry and loads the value. A shorter hit needs the site to cache the
function itself and a way to invalidate it when a prototype's value is
overwritten; `fs_watch_epoch` covers added and deleted keys and prototype
changes only.
