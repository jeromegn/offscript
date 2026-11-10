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
