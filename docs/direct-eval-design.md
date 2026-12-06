# Direct `eval` design notes

Status: design only. Direct `eval` is not implemented. The current compiler rejects
calls named `eval` in `src/syntax_support.rs:188-200` (and optional calls at
`:41-60`). Vendored JAWSM has a literal-string parser stub at
`vendor/jawsm/src/lib.rs:1589-1615`: successful parses reach `todo!()`, while
nonliteral and no-argument forms also reach TODOs. Keep these cases classified
as unsupported until execution semantics are implemented; do not turn a
compile-time capability check into a Test262 pass.

## Runtime and frame constraints

The backend parses source units before constructing a translator, then lowers
them into static Wasm (`src/backend.rs:149-204`). Host imports are linked when
the module is instantiated (`src/host.rs:174-178`); they cannot add functions to
that module or inspect its Wasm locals. A second JavaScript engine would also
have a separate object and closure identity model.

JAWSM functions receive `$parentScope`, `$this`, `$arguments`, and `$meta`, and
create `$scope` plus `$new_target` (`vendor/jawsm/src/lib.rs:1194-1211`). The
translator tracks strictness and passes it to function creation (`:1177-79,
:1377`); `new.target` reads the caller's `$new_target` local (`:2381-87`).
However, `src/bindings.rs:1-14` documents that uncaptured bindings can live only
in Wasm locals. Dynamic name resolution cannot access those locals. Supporting
eval in such a function therefore requires deoptimization to addressable
bindings or another explicit frame representation.

## Required semantics

- **Intrinsic identity and directness:** direct eval requires both a Reference
  whose referenced name is `eval` and a resolved function SameValue-equal to
  the current realm's intrinsic `%eval%`. The binding may be lexical or global:
  a lexical binding named `eval` that contains the intrinsic is still direct.
  A shadowed or overwritten binding containing another function is an ordinary
  call. Parentheses preserve directness; aliases, property calls, comma
  expressions, and optional calls are indirect. Replacing `globalThis.eval`
  changes the resolved value, but must not change which function is the
  current realm's intrinsic for this identity check.
- **Argument behavior:** a direct call with no arguments returns `undefined`.
  A non-string first argument is returned unchanged. A string is parsed and
  evaluated. These paths still need ordinary callee/argument evaluation order
  and call behavior.
- **Parse and error timing:** invalid eval source produces a `SyntaxError` at
  the eval call, after the callee and arguments have been evaluated, and before
  any eval body effects. Parsing/early-error validation must finish before
  executing eval code. A malformed string must not become a compile-time error
  for the containing program, nor may it be deferred until after partial eval
  execution.
- **Caller context:** direct eval resolves names through the caller's lexical
  environment, including TDZ behavior. It has an eval lexical environment
  separate from its variable environment. Lexical declarations do not escape;
  sloppy `var`/function declarations target the caller's VariableEnvironment,
  while strict eval declarations remain isolated. Declaration conflicts with
  caller lexicals must be detected before execution. Eval strictness is caller
  strictness OR a `"use strict"` directive in the eval source.
- **Other inherited syntax/runtime context:** `this` and `new.target` reflect
  the caller. Direct eval inside a class private environment can resolve its
  private names; `super` and `new.target` syntax have context-sensitive early
  errors. A parser initialized with a fresh `Scope::default()` cannot establish
  these contexts by itself.

## Safe initial slice

A practical first lowering experiment is **literal-source-only inline eval**:
recognize calls proven to resolve to the original intrinsic, parse their
literal source before emission, emit the accepted AST in the enclosing Wasm
function, give it a dedicated lexical scope, preserve its completion value,
and route that function's bindings through checked Scope storage. This can
validate the AST-to-Wasm path without pretending runtime-generated code works.

Initially restrict the source grammar to expression/statement forms with no
declarations, private names, `super`, or `new.target`; require inherited strict
mode behavior to be modeled explicitly. Do not specialize a call merely
because its text is `eval`: a binding containing a different function must
remain an ordinary call. Even for literal source, invalid syntax must throw at runtime
call time, after argument evaluation, rather than fail compilation of the outer
script. If the implementation cannot preserve that timing, leave the form
unsupported. Nonliteral strings, eval declarations, and context-sensitive
forms remain unsupported until a runtime code/frame design handles them.

This slice is not general direct eval support and should not clear the 22
eval-related `unsupported-compiler` results in
`/data/offscript-precision-integrated-sample-559/results.jsonl` as a group. Retire
only variants whose exact syntax and timing are covered by implementation and
conformance checks.
