# Remaining oxc native fallbacks

Branch `agent/oxc-frontend`, session base `06c35bd3` (merged as requested).

## Completed step: BigInt literals

Oxc native lowering now consumes oxc's normalized decimal digits directly.
Up to 64 digits use the existing compact fixed array; larger literals fill one
I32Array incrementally, avoiding an unbounded operand stack. The temporary root
is cleared before calling the existing runtime constructor. No retained AST,
cache, host crossing, or runtime helper is added. BigInt result allocation and
digit copying inside the existing runtime constructor remain.

`FERROSCRIPT_OXC_NATIVE_STATS` now reports syntax rejection identifiers on the
unsupported path only. Script helpers, parse errors, and semantic rejection have
separate identifiers. The syntax diagnostic is the last rejected AST node; a
body can contain several unsupported constructs. There is no walk or allocation
on the supported path beyond the existing support check.

## Focused validation

Receipts under `target/remaining-native/` (not committed):

- Linked threshold 2: 12 cases, 38 requests / 28 oxc / 10 Boa, zero failures.
  On the five preexisting scripts the previous log had 36 / 4 / 32; the new
  regression adds two oxc requests. Remaining selected fallbacks are deferred
  script helpers. These are selection counts, not a full-corpus result.
- Independently linked threshold 2: the same 12 cases pass.
- New regression `oxc-native-bigint-literals.js`: ordinary unoptimized module
  passes. Covers decimal/radix separators, large literals, unary minus, repeated
  creation and generator suspension.
- Three-sample Zoo, warmed execution, setup subtracted, threshold 2 versus
  eager: raytrace -1.671%, richards -0.061%, deltablue +0.159%.
  Probe built with the agent wrapper's test262 profile; these measure generated
  runtime execution, not frontend compilation or RSS.
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Remaining work

The full `FERROSCRIPT_OXC_NATIVE_STATS=assert` goal is not achieved. Deferred
script/preparation helpers still use Boa, alongside unsupported native syntax.
The baseline rejection selection (122 scripts, 244 variants) passed with
1,424 requests / 1,024 oxc / 400 Boa. That selection was derived from the old
full-corpus log and is not claimed to cover every current fallback.

Largest diagnostic groups in that baseline: assignment 50, expression 44,
tagged template 38, BigInt 32, class expression 29, break 24, block function 17,
for-of 16. Counts are one last syntax rejection per request; unclassified
wrapper/preparation rejections are additional. Computed assignment targets are
the largest actionable group; preserve numeric keys and once-only object-key
conversion with the existing fs_reference_key helper.

Then migrate eager children (the BigInt-native-only child fixture still has its
creation fallback), and implement streaming wide call/new arguments before
removing the 64-argument guard. Full assertion, checkpoint gates, preparation
measurements, and full-corpus correctness remain for the integrator.

Integrator Test262 directories: `language/literals/bigint`,
`language/expressions/addition`, `language/expressions/generators`.
