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
measurements and passing correctness/steady-state gates are recorded in
`tiered-execution.md` and `benchmarks/tier0-syntax-a-2026-11-05.json`.
The cold-load gate remains above two seconds.

The final shipping matrix is the union of the complete directories in
`bench/tier0/syntax-a-test262-paths.txt` and the deterministic 8-per-group sample.
The syntax subdirectories were already contained in the parent expressions and
statements directories, so naming them explicitly does not increase the
22,013-file / 41,989-variant selection. The full gate uses sample size zero on
that union; using sample size eight on the directory list alone would sample
those directories. An initial 2,184-variant subset run was interrupted when
that distinction was noticed and is not the exhaustive gate.

The new syntax fixture compares exact output at each tier boundary, including
nullish assignment's one-time key/reference evaluation, skipped chain
arguments, grouped method receivers, Symbol conversion before later template
substitutions, lone UTF-16 surrogates, multiple labels on a captured classic-for
binding, and labelled lexical unwinding. Optional calls in a return position
reuse the interpreter's existing self-tail-call path. A 10,000-deep optional
recursive probe hit the existing native tier's call-depth limit at threshold
zero; the shared exact-output fixture uses depth 100 and passes all policies.

Remaining ordinary costs are those of the existing property/call/ToString and
string-concatenation helpers. String substitutions can allocate; temporary
register roots remain until overwritten or the frame is popped. Windows remain
bounded by the existing 512-register function limit and 65,536-root store table,
and all corpus scripts end with an empty register stack. No Scope storage,
island granularity or parameter support was changed by this lane.

For-of and for-in retain their existing native fallback, including labelled
forms. Their future interpreter implementations must thread labels into their
loop branch targets and preserve iterator closing on exits to outer labels;
this lane only adds labels to the already supported classic-for/while/do loops.
