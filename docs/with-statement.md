# The `with` statement and object environments

Status: implemented for scripts, whole modules and linked units, including
direct eval inside `with`, `with` inside eval code, and a host API that
compiles a function with host-supplied object environments (inline event
handlers). Lane: with-statement.
Code: `vendor/jawsm/src/object_environments.rs` (rewrite and stripping),
the `fs_with_` functions after `fs_delete_identifier` in
`vendor/jawsm/src/wasm.rs` (runtime), `translate_with` and
`with_identifier_callee` in `vendor/jawsm/src/lib.rs` (lowering),
`fs_direct_eval_with_base` and `fs_scoped_function` in `src/dynamic.rs`.

## Semantics

`with (expression) statement` evaluates the expression, applies ToObject
(a TypeError for null and undefined), and runs the statement with a new
Object Environment Record (withEnvironment true) in front of the current
lexical environment. Strict code cannot contain `with`; Boa reports the
early SyntaxError. Inside the body every identifier reference goes through
the object first:

- **HasBinding**: HasProperty(object, N); if found, Get(object,
  @@unscopables), and when that is an object, ToBoolean(Get(unscopables, N))
  blocks the binding.
- **GetBindingValue**: HasProperty again (a getter or Proxy trap may have
  removed the property since resolution), then Get; a missing property is
  undefined in sloppy code and a ReferenceError in strict code.
- **SetMutableBinding**: HasProperty again (strict code throws a
  ReferenceError when the property is gone), then Set(object, N, V, strict).
- **DeleteBinding**: object.[[Delete]](N).
- **WithBaseObject**: a call through a reference that resolved to the object
  environment has the object as `this` (`f()`, `(f)()`, tagged templates,
  and `eval(...)` when the property is not %eval%).

References are resolved before the right-hand side is evaluated, so an
assignment, compound assignment, update, var initializer or destructuring
target keeps the environment it resolved even when evaluation deletes the
property. A Proxy binding object observes exactly the specification's trap
sequence (`tests/js/with-statement-proxy.js`). `var` declarations in the body
are hoisted to the variable environment, but their initializers assign
through the object (PutValue(ResolveBinding(x))). Functions created in the
body close over the object environment. The completion value is
UpdateEmpty(C, undefined).

## Representation

An object environment is an ordinary `Scope` whose `size` is -1 and whose
only entry is the binding object:

```
Scope { parent: outer, entries: [object; 1], size: -1 }   // fs_with_scope
```

Every existing name lookup (`get_variable`, `assign_variable`,
`variablemap_get`, the global caches, realm lookup) scans `size` entries, so
it finds nothing there and moves on to the parent: code that does not know
about object environments resolves exactly as before. A declaration into
such a scope would write entry -2 and trap rather than corrupt the object
slot; lowering never targets one (renamed lexical bindings, the only
declarations into the current Scope without a block environment, are off
while `with_depth > 0`).

The `fs_with_` runtime functions walk the chain, checking the object of each
object environment and the entries of each declarative scope (skipping empty
ones), and continue into the global environment as the ordinary functions
do:

| Ordinary | Object-environment variant |
| --- | --- |
| `get_variable` | `fs_with_get_variable` (one walk, reads the found slot) |
| `get_variable_for_typeof` | `fs_with_typeof_variable` |
| `fs_resolve_binding` | `fs_with_resolve_binding` (returns the object environment itself) |
| `fs_get_binding_reference` | `fs_with_get_binding_reference` |
| `fs_put_binding_reference` | `fs_with_put_binding_reference` |
| `fs_delete_identifier` | `fs_with_delete_identifier` |
| (call `this`) | `fs_with_reference_this` |

## Lowering

The translator lowers identifiers inside `with` exactly as elsewhere. It
counts `with_depth`, the object environments that may lie between the code
being lowered and its own scope chain, across function boundaries, and then
`object_environments::rewrite` turns the binding operations on `$scope`
into their variants when a function is finished (before hoisting turns var
declarations into assignments):

- in a function that is not itself inside `with`, the operations inside its
  `with` bodies, each kept in a block labelled `$fs_with_body-N`;
- in a function nested in `with` (and in direct eval code called there), all
  of them, except names the function declares itself at function level
  (parameters, var and function declarations, its arguments object) outside
  its own `with` statements: its function scope always lies between those
  references and the object environments. A function inside `with` that only
  names its own bindings keeps every optimization.

`assign_variable` and var declarations with an initializer become
`fs_with_resolve_binding`, the value, then `fs_with_put_binding_reference`;
a var declaration also keeps an initializer-less declaration for hoisting.
Var binding patterns inside `with` are lowered as assignment patterns
(computed key, then reference, then value) plus those declarations.
Identifier callees and tags get the reference's `this`. The `console.log`
and legacy `setTimeout` shortcuts are off inside `with`, since the object may
define those names. Class field initializers, which join their constructor
after it is finished, are rewritten with it again.

Direct eval passes flag bit 8 when the call is inside `with`; the eval unit
is compiled with `with_depth = 1`, and the flag is part of the reuse key, so
the same source evaluated inside and outside `with` compiles twice.

## Optimizer interaction

- **Binding optimizer.** A function that calls an `fs_with_` function is
  opaque (`src/bindings.rs`, as for `$fs_direct_eval`), and opacity
  propagates to every enclosing function, so every binding that code inside
  `with` can name stays in a named `Scope`. Functions nested in `with` that
  only use their own names have no such calls and stay optimizable.
- **Lexical locals.** Boa's scope analysis marks every binding referenced
  inside `with` as escaping, so it is never renamed; the translator also
  renames nothing while `with_depth > 0`, and the rewrite leaves renamed keys
  alone.
- **RegExp elision.** `with` stays "dynamic code" for `src/feature_use.rs`:
  an identifier in a `with` body can be any object's property, including a
  call of a property named `constructor`. A program with `with` links the
  RegExp engine and the normalizer.

## Programs without `with`

`generate_module()` contains the `fs_with_` functions, and
`backend::start_scripts_options` removes them (`object_environments::strip`,
`WatModule::retain_functions`, which rebuilds the function table in
insertion order) before anything is translated when no script contains a
`with` statement. They add no data, globals or types, so the output is
byte-identical to the compiler before this lane: verified for `print(1)`, the
119 `tests/js` scripts that compiled at `5f496fbe` and the six Zoo workloads
(`richards`, `deltablue`, `crypto`, `raytrace`, `navier-stokes`, `splay`)
against the `5f496fbe` binary. The separately compiled runtime always keeps
them (`backend::start_runtime_scripts`), since units and eval code are not
known when it is built.

## Host-supplied object environments

Inline event handlers (`onclick="..."`) are `with` semantics in practice:
HTML's "getting the current value of the event handler" compiles the
attribute as a function body whose scope is

```
NewObjectEnvironment(element, true,
  NewObjectEnvironment(form owner, true,
    NewObjectEnvironment(document, true, realm.[[GlobalEnv]])))
```

with parameters `event` (or `event, source, lineno, colno, error` for
`onerror`), non-lexical `this`, and strictness from the body's own
directive. Nothing about this needs the `with` statement itself: it needs
object environments on a function's scope chain and code compiled to
resolve through them.

### Host API

Implemented for hosts with the runtime compiler (the separately compiled
runtime and its dynamic units, `src/dynamic.rs` and `src/units.rs`):

- `fs_scoped_function(objects: (ref $JSArgs), first: i32, parameters,
  body) -> anyref`, a runtime export: ToString of the parameters and body,
  then a chain of object environments for `objects[first..]`, outermost
  first, in front of the running realm's global scope, and a function
  compiled from `(function (parameters\n) {\nbody\n})` in it. A Rust host
  builds the argument list with the runtime's own exports
  (`create_arguments_3(document, form, element)`).
- `__es.scoped_function(parameters, body, ...objects)`, the same for hosts
  whose glue is script (the preludes of a browser runtime). It is a
  property of the runtime's private `__es` object, not a global, so scripts
  do not see it on globalThis (`tests/js/prelude_globals.js`).

Internally this is `DynamicKind::ScopedFunction` (9): the parameters and the
body are each checked as the Function constructor checks them (so neither
can close the other's syntax), and the source is compiled like direct eval
code whose lexical environment is the chain (passed through the direct eval
context globals) and whose variable environment is the global one, with
`with_depth = 1`. Code in the handler resolves names through the objects
exactly as code in a `with` body; functions it creates keep the chain. The
store's reuse map serves the same parameters and body again, so the
handlers of many elements with the same attribute text compile one unit and
each evaluation creates a new closure over its own chain.

What a browser host still decides: which objects form the chain (the form
owner, a WindowProxy for the global object), the handler function's name
and source text (`toString` shows the compiled function expression), error
reporting for a SyntaxError (the call throws it), and the realm to enter
(`fs_realm_enter`, docs/realms.md) before calling. A whole module compiled
ahead of time cannot do this (it has no compiler); an AOT-compiled page
whose handlers are known could instead lower each handler as a function
nested in `with (document) with (form) with (element)`, which this lane's
lowering already supports.

## Measurements

Test262 (pinned suite, shipping configuration, against the merge queue's
recorded trunk statuses at `25c3652`):

| Selection | Variants | Passing before | Passing after |
| --- | ---: | ---: | ---: |
| `language/statements/with` | 182 | 22 | 182 |
| Files containing a `with` statement (476 files, excluding Temporal's `.with()`) | 470 | 165 | 469 |
| `with` files plus `annexB/language`, `language/eval-code`, `language/identifier-resolution`, `language/expressions/typeof`, `language/expressions/delete` | 1,966 | 1,588 | 1,892 |
| Stratified sample (`--sample-per-group 1`) | 559 | 549 | 551 |

No variant that passed before fails. The one `with` file still failing,
`language/expressions/call/tco-non-eval-with.js`, needs a tail call through
a non-intrinsic `eval` (100,000 frames); its siblings
`tco-non-eval-{function,global}.js` fail the same way without `with`. The
remaining failures in the larger selection are Annex B function-in-block
semantics in eval code and other eval gaps that do not involve `with`.

Name lookup inside `with`, user-space instructions per iteration of
`for (var i = 0; i < n; i++) sum += i` (about seven binding operations;
the count for 3,000,000 iterations minus 1,000,000, divided by 2,000,000;
whole modules, shipping configuration):

| Variant | Instructions per iteration |
| --- | ---: |
| function locals (Wasm locals) | 84 |
| the same loop on sloppy global variables | 5,580 |
| inside `with ({})` (every name misses the object) | 7,445 |
| inside `with ({ sum: 0 })` (`sum` is the object's) | 7,861 |
| inside `with ([1, 2, 3])` (misses walk Array.prototype) | 18,408 |
| a function nested in `with` that names only its own bindings | 90 |

A miss costs a HasProperty on the object and its prototypes; a hit costs
two HasProperty calls, the @@unscopables Get and the value's Get, as the
specification requires. A first version that resolved and then read
through two walks took 9,139 (`with ({})`) and 6,193 (nested function);
reading the found slot in one walk and skipping empty scopes gave the
numbers above, and leaving a nested function's own names alone gave 90.
There is no cache: an inline cache keyed by the object's shape and the
name, invalidated by the object's and its prototypes' changes, would bring
hits close to property reads.

Code: the runtime part is about 1.3 KB of Wasm, in programs with `with` and
in the separately compiled runtime; every other program is byte-identical.
Compile time of programs without `with` grows by generating and dropping
the twelve functions: +0.05-0.1% compile instructions on the Zoo workloads
(about 5 M of 9 G). Programs with `with` also link the RegExp engine and
the normalizer (about 360 KB), as before for any dynamic code.
