# Speculative regions

A small promoted function can start with a *region* of native code specialized
for values seen while interpreting its bytecode. A region may inline one known
callee. The planner in `src/tier0/speculation.rs` selects instructions and
`src/speculative.rs` emits checks for their assumptions. A failed
check continues the same activation in the interpreter, at the instruction
that failed, with the accumulator and registers as they were. Nothing before
it runs again. Eight misses in a row retire a region, and later calls use the
ordinary promoted body.

Property reads, captured bindings, `+ - * / <`, forward branches and one known
callee are available in ordinary builds. The [adaptive-codegen](adaptive-codegen.md)
feature also supports the following instructions.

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

Loops, stores, allocation, general calls, inherited reads, `.length` of arrays
and strings, and functions with their own scope still use the ordinary body.

`OFFSCRIPT_SPEC_STATS=1` prints each plan as it is compiled.
`OFFSCRIPT_SPECULATE=0` disables regions. The runtime global
`fs_tier0_deopts` counts exits.
