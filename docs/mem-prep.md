# AST-free subtree handler (preparsing remains opt-in)

Base: `904fb02f` on `agent/mem-prep`. This is a stable intermediate toward a
shared syntax-only grammar handler, not a default-on preparser. The unit format
is unchanged. The tiered cache identity advances to `syntax-handler-v76` so old
cached units cannot bypass the restored enclosing-context validation.

## Controls

- `FERROSCRIPT_PREPARSE_SCRATCH=1` enables the existing experimental preparation
  path, now trying the AST-free handler before scratch AST construction.
- Also set `FERROSCRIPT_PREPARSE_AST=1` to retain the previous scratch-only driver
  for comparisons. Unset it to use the syntax handler.
- `FERROSCRIPT_PREPARSE_STATS=1` reports `syntax_only` alongside total summarized
  functions. The counter includes children, and parser checkpoints rewind it.
- Unsetting `FERROSCRIPT_PREPARSE_SCRATCH` keeps ordinary preparation unchanged.

## What changed

The vendored oxc parser uses its existing lexer to recognize a closed grammar
without constructing expression/statement AST nodes or semantic tables. It
emits declaration, free-reference, static-name and child-header records directly.
The outer parser materializes only the existing synthetic headers/scope packets.
The existing semantic/catalog adapters resolve those packets against ancestors.

Supported subtrees include ordinary function declarations/expressions, block
arrows and concise arrows, simple parameters, root let/const and function-scoped
var declarations, returns/throws, arrays, calls/members, assignments/updates,
ordinary unary/binary/logical/conditional expressions, if/else, while/do, and
classic var/expression for loops. Parents preserve declarations and their flags
for child captures; leaves discard locals after filtering free references.
Function/parameter aliases merge as in the full checker. Arrow assignment
precedence and lexical this/arguments are preserved.

The handler checks duplicate/conflicting declarations, duplicate parameters,
assignment targets, loop targets, ASI and throw/newline restrictions. Only
strict-compatible body spellings are accepted, so inherited strictness cannot
hide an error. Strict directives remain in synthetic bodies; real headers still
receive enclosing-context validation. Strict-sensitive spellings, escapes,
regexps, private/super context, eval, classes/methods, patterns, lexical loop
layouts, labelled targets, try/switch and unsupported operators/productions
rewind into the existing full grammar and semantic checker. Conservative NoIn
handling can also fall back for valid parenthesized `in` expressions in for
initializers. Rejected syntax-handler attempts never certify a body.

Scope packets now restore the enclosing-context checker visit for `arguments`
references. This fixes an existing eviction bug that hid class-field/static-block
early errors, while preserving ordinary function and computed-key uses. Other
packet references still avoid semantic node construction.

The current grammar is deliberately conservative and separately implemented in
`vendor/oxc_parser/src/preparse/syntax.rs`; the complete parser remains the
correctness fallback. Generalizing it into shared grammar productions is still
required before making broad coverage/default-on claims.

## Costs and ownership

Each accepted subtree avoids scratch AST allocation, parameter cloning, semantic
construction and AST fact scans. Per-body temporary hash tables hold borrowed
source names; only coalesced free uses and root declarations survive as vectors.
Unescaped string names borrow their literal interiors instead of allocating a
decoded copy. Ordinary identifier expressions test lexer lookahead before any
arrow-header vectors/maps are allocated. Names, bindings and child records have
script-local lifetimes; no new thread-local roots or persistent cache were added.

The existing 32 KiB subtree source window and combined nesting guards bound
speculation. Unsupported attempts drop their temporary maps and rewind the lexer
before scratch parsing. Scratch reuse is still script-local and trimmed at
2 MiB; the compiler's existing 64 MiB warm-pool budget, idle release and explicit
host release call are unchanged. Main-arena synthetic headers and per-body
packet vectors remain. Unsupported parents can still repeat grammar work, and
accepted scratch parents still construct ASTs for descendants the syntax handler
could otherwise handle. These are remaining costs, not eliminated costs.
Deferred size estimates use token work rather than exact eager AST node counts.

## Validation

Focused tests compare eager and summarized captures, captured-binding mutability,
parameter/storage flags, function kind/strictness/arguments flags, lexical
this/new.target and the exact static-name ABI, including anonymous functions.
A panic callback proves that a nine-function nested function/arrow subtree
never reaches scratch AST/semantic validation. An expression matrix checks
2,592 combinations against full parsing, including invalid arrow/assignment
precedence. Cold early errors, source-window fallback and parser rewind have
separate cases. The new JS regression covers execution, mapped arguments,
closure mutation, reflection and feature-guarded eval errors.

All seven focused tests pass. The complete catalog oracle matches eager
preparation for base.js (15,452 functions, 5,221 summarized, 3,016 AST-free) and
TypeScript (21,454 functions, 10,039 summarized, 7,993 AST-free). These are
structural correctness/coverage checks, not performance measurements.

With preparsing and encode checking enabled, the filtered `tier0-preparse`
linked and independent corpora pass at inf and 2: eight cases per path/setting,
covering both optimization configurations. Independent inf reports no native
bodies, contexts or promotions. The new JS regression passes both whole-module
configurations. Function/arrow Test262 passes 1,426/1,426 variants in each
optimization configuration. Standard Test262 uses the native conformance
adapter; parser oracles and tier-0 corpora exercise experimental preparation.
Eight focused class/arguments variants also pass in both configurations after
the enclosing-context fix. The scratch-only switch passes the new regression
through both linking paths at threshold 2 with encode checking.
The focused bootstrap-tier/cache replay test passes with the new cache identity.
The integrator's checkpoint gates and preparation/page measurements were not run.

## Performance decision and next step

No new instruction/cycle/fault/RSS measurements were taken, per lane instructions.
The supplied `904fb02f` option-on baseline still misses the targets: base.js
instructions +10.3%, faults -11.8%, RSS -7.6%; TypeScript +17.7%, -10.9%, -8.4%.
Removing work for accepted bodies is an expected benefit, not measured evidence
that the new path meets the requested <=main instructions/cycles and >=20%
fault/RSS reductions. Preparsing therefore remains **off by default**.

Next, measure option-on coverage and counters against main and scratch-only.
Use `syntax_only` counts to distinguish coverage from cheaper accepted bodies.
Profile fallback reasons, then extend shared syntax handlers for common
unsupported productions (object/new expressions, try/switch and lexical loops),
retaining all early errors. Add an offset/context-keyed validated skip cache so failed parents
and first-call reparses can reuse child summaries. Then replace remaining AST
header/layout consumers with flat records. Recheck the page and first-call cost
before considering a default change.

Integrator Test262 selections, with the option exported:
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`.
Run the linked/independent corpora at inf and 2 with encode checking as well.
