# Speculative regions

A small promoted function can start with a *region* of native code specialized
for values seen while interpreting its bytecode. A region may inline one known
callee. The planner in `src/tier0/speculation.rs` selects instructions and
`src/speculative.rs` emits checks for their assumptions. By default, a failed
check continues the same activation in the interpreter, at the instruction
that failed, with the accumulator and registers as they were. Nothing before
it runs again. Eight misses in a row retire a region, and later calls use the
ordinary promoted body.

All builds support property reads, captured bindings, `+ - * / <`, forward
branches and one known callee. The [adaptive-codegen](adaptive-codegen.md)
feature, enabled by default, adds the following instructions.

| Bytecode | Guard |
|---|---|
| `===`, `!==`, `== null`, `!= null`, `!`, `typeof x === "..."`, `=== "text"` | None needed for the comparison itself |
| `<=`, `>`, `>=` | Two Numbers |
| `typeof o.m === "function"` | Own data property at the site's shape |
| `a[i]` | Array, dense element in range, not a hole |
| `const` and `let` kept in registers | None, except in the TDZ |
| String literals, default arguments | None |

A region needs two guarded instructions. A tail shared by two arms counts
once. With the feature, a body gets no region if one of its property sites has
only seen getters, inherited, absent or primitive properties, or if it adds to
a string literal. Those checks would miss every time.

By default, loops, stores, allocation, general calls, inherited reads, array
and string lengths and functions with their own scope use the ordinary body.

`OFFSCRIPT_SPEC_STATS=1` prints each plan as it is compiled.
`OFFSCRIPT_SPECULATE=0` disables regions. The runtime global
`fs_tier0_deopts` counts exits.

## Experimental promotion options

These experiments require `adaptive-codegen`. Each is off by default.
Use a fresh cache directory for each configuration when comparing startup.
For example, to try wider regions on a server, run

```sh
OFFSCRIPT_SPEC_EXTEND=1 offscript serve server.ts
```

* `OFFSCRIPT_SPEC_EXTEND=1` lets a region inline several known callees up to
  two calls deep. They can still be interpreted when the caller is promoted.
  It also handles inherited data properties, array and string lengths, bitwise
  arithmetic and more branches. Cold arms can exit directly to the interpreter.
  Inlined operations must have no observable side effects. A failed guard in
  an inlined callee resumes at the outermost call with its original arguments.
  The planner limits each region to 96 steps and each batch to 64 regions and
  1,024 steps.
* `OFFSCRIPT_SPEC_SCOPES=1` requires `OFFSCRIPT_SPEC_EXTEND=1`. On paths
  where the local environment cannot escape, the compiler keeps parameters
  and local bindings in registers. It checks initialization before reads.
  For example, a function may return a number in the common case and a
  closure on another branch. The common path can skip creating the scope.
  A failed guard or the branch that creates the closure starts the ordinary
  compiled body with the original arguments. This is safe only because the
  region exits before any observable side effect. The limit is four incoming
  argument slots and 48 registers including virtual bindings and copies.
* `OFFSCRIPT_SPEC_CAPTURES=1` also requires `OFFSCRIPT_SPEC_EXTEND=1`.
  A named capture can remember where to read a binding. Every hit checks
  the environment's identity and reads the current value, including for a
  live import. Global environments, potentially shifting slots and prefixes
  longer than 1,024 slots use the ordinary checked read. After eight fills
  or a failed proof, a site waits 1,024 checked reads before probing again.
  Each worker can retain two environment references per site and one per
  unit for prefix checks until a major collection. Minor collections may
  clear these caches sooner.
* `OFFSCRIPT_READ_FEEDBACK=1` selects property checks from the interpreter's
  live lookup caches. A promoted function can handle own data properties,
  inherited values, absent properties and own accessors in place. The
  interpreter indexes at most 64 reads per body. A batch keeps at most 512
  predictions. Conflicting predictions for the same name in a function are
  discarded. Each worker checks its own current layout and prototype chain.
* `OFFSCRIPT_NATIVE_FEEDBACK=1` lets promoted code call a built-in's scalar
  entry directly at a site that has consistently called that built-in.
  The guard checks the current callee, realm and calling convention.
  Other calls keep the ordinary dispatcher. A unit can specialize at most
  256 such sites.

Wider regions and property predictions use live background module promotion.
Shared code contains guards, never a copy of another worker's object or closure.
The profile and options participate in the compilation cache key. A property
profile also prevents reuse of a larger saved group of functions for a subset.
These tradeoffs can increase compile time and code size.

Use `OFFSCRIPT_TIER_STATS=1` to inspect emitted sites and
`OFFSCRIPT_SPEC_STATS=1` to inspect planner decisions.
`OFFSCRIPT_GUARD_STATS=1` adds execution counters to the generated code.
Workers report each unit's counts immediately before replacing it with
code using the learned block layout. These counts cover only that part of
training and omit units that never switch. `scoped` counts entries into
regions that virtualize their own scope, and `scoped_miss` counts restarts.
`capture_read` counts cache probes, `capture_miss` counts identity mismatches
and `capture_fill` counts successful fills. A cache miss may still finish
the region through a checked read. Disable counters when timing.
