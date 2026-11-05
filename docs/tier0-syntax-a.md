# Tier 0 syntax lane

The lane starts at `44e1c31d` and is limited to optional chains, nullish
coalescing/assignment, untagged templates and labelled break/continue. Scope
storage and native-island granularity belong to the parallel outer lane.

Optional-chain guards branch over the remaining chain before evaluating a
computed key or call arguments. Parentheses create a separate short-circuit
region while preserving a member receiver. Calls reuse the existing compact
scalar/vector call operands and property reads retain their existing site cells.
Nullish coalescing shares a branch opcode with nullish assignment; assignment
resolves and reads the reference once, before RHS effects. `base.js` has no
`??=` occurrences, but the implementation covers it.

Template quasis use the existing UTF-16 static string encoding. Substitutions
call the existing ToString helper, which requests the string primitive hint
and rejects Symbol, before the next substitution is evaluated. Each template
uses one reusable temporary for concatenation. Tagged templates retain the
existing native source-site identity fallback.

Label names and branch lists exist only during emission. Labelled loop targets
point at the existing loop update/test and unwind the same lexical environments
as unlabelled branches. Labelled non-loop statements have separate break
targets which unlabelled breaks skip. There is no runtime label map or wrapper.

The expected savings are fewer native bodies compiled during load. Nullish
checks allocate nothing and cross no host boundary. The shared runtime gains
three handlers (nullish/non-nullish branch and ToString); bytecode cache policy
is v12. Bytecode, site cells, static strings and jump fixups live for the unit's
lifetime as before; no new guest cache, queue or retained root is introduced.

Development evidence: exact-output boundary tests pass at 0, infinity and 2
in shipping and unoptimized configurations. The requested four Test262
subdirectories pass 273/273 variants at infinity, unoptimized. Final checkpoint
measurements and integration gates are recorded in `tiered-execution.md` and
the lane's receipt when complete.
