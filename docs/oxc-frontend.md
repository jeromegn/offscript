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
- New regression `oxc-native-bigint-literals.js`: ordinary default and unoptimized modules
  pass. Covers decimal/radix separators, large literals, unary minus, repeated
  creation and generator suspension.
- Three-sample Zoo, warmed execution, setup subtracted, threshold 2 versus
  eager: raytrace -1.671%, richards -0.061%, deltablue +0.159%.
  Probe built with the agent wrapper's test262 profile; these measure generated
  runtime execution, not frontend compilation or RSS.
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Completed step: computed references

Native assignment/update targets now accept arbitrary supported computed-key
expressions. Simple assignments retain key conversion at the write, after RHS
evaluation. Compound reads and updates use `fs_reference_key` once, preserving
numeric keys and sharing a converted object key with the write. Super keeps its
existing conversion/receiver plan. No new runtime helper or retained cache.

- Broad linked threshold 2 selection: 26 cases, 212 requests / 210 oxc / 2 Boa,
  zero failures. The same preexisting scripts had 202 / 175 / 27 in the baseline.
  Request totals change when native owners use oxc to compile their children.
  The two remaining requests reject for-in syntax.
- The same independently linked selection passes (26 cases).
- `oxc-native-computed-references` plus `compound-assignment-key-once` pass with
  `FERROSCRIPT_OXC_NATIVE_STATS=assert` in linked and independent execution:
  four variants each, zero Boa. The new case covers conversion order, one-time
  coercion, Symbols, null receivers, numeric typed-array indices and suspension.
- All ordinary `oxc-native-*` modules pass: 48 default/unoptimized variants.
- Three-sample Zoo: raytrace -1.671%, richards -0.061%, deltablue +0.160%.
  Same probe/profile and measurement limitations as above.
- Compound nonliteral keys add a runtime reference-key call; simple writes and
  literal keys incur none. Primitive numeric keys stay numeric. Generated code
  size, frontend instruction count and RSS were not measured.

## Completed step: logical assignment

Oxc lowers `&&=`, `||=` and `??=` through the same once-only reference plan.
The RHS, inferred anonymous-function name and write are inside the selected
branch. Skipped writes do not check const mutability. Private/super targets
reuse their existing reference accessors. No extra scope or try region.

- Linked and independent threshold 2 selection: six cases, zero failures.
  Linked: 26 requests, all oxc. The two preexisting scripts had 10 / 8 / 2;
  the new regression and newly explicit native children change request totals.
  Independent selection also passed `FERROSCRIPT_OXC_NATIVE_STATS=assert`.
- New ordinary module: default and unoptimized variants pass. Covers getter/
  setter counts, object-key coercion, name inference, skipped const writes,
  nullish versus falsy values, and suspended RHS evaluation.
- Three-sample Zoo: raytrace -1.672%, richards -0.061%, deltablue +0.160%.
- Remaining allocation behavior is the existing RHS/reference work. Skipped
  RHS paths allocate nothing new; resident memory and code size not sampled.

## Completed step: tagged templates

Native tags share ordinary call reference/receiver lowering and the existing
script namespace + absolute UTF-16 offset registry. Template and class endpoints
share one source scan. The temporary sorted offset vector dies with the compile;
only source containing backticks needs the extra syntax walk. Legacy borrowed
islands keep their old eligibility. A common emitter accepts a source offset
without requiring a Boa Position. Substitutions stream into one exact JSArgs;
suspended calls clear completed buffers, receivers and callee roots. Tagged
self tail calls retain the existing identity-guarded return-call path.

- All prior tagged-rejection scripts plus the new regression: linked threshold
  2, 26 variants, 264 requests / 254 oxc / 10 Boa, zero failures. The baseline
  preexisting selection was 250 / 202 / 48. Independent selection also passes.
- The narrower template-named selection passes both linked modes: ten cases,
  70 / 64 / 6 linked. All ten ordinary template module variants pass.
- New case covers cold/promoted factory site identity, receiver binding, frozen
  arrays, raw/invalid escapes, UTF-16 offsets, suspended arguments and tail calls.
- Three-sample Zoo: raytrace -1.672%, richards -0.061%, deltablue +0.160%.
- Remaining costs: first-use template-array creation and the existing registry
  live with the script; each call allocates its argument buffer as before. No
  new persistent map or host crossing. Code size and RSS remain unmeasured.

## Completed step: delete references

Oxc emits identifier/property deletion without reading the reference. Computed
keys use the suspension-safe pair plan. Super deletion resolves derived `this`
before evaluating a computed key and throwing, without key coercion/base access.
Optional-chain deletion remains guarded. Existing runtime delete helpers retain
strict-mode and Proxy behavior; no runtime allocation or helper was added.

- Linked/independent threshold 2 selection: 16 variants each, zero failures.
  Linked: 154 / 150 / 4, versus baseline existing selection 136 / 118 / 18.
  Remaining requests are script helpers and for-in.
- Eight ordinary delete variants pass. New case covers lexical shadowing,
  absent names, getter avoidance, object/Symbol keys, strict failure and yields.
- Three-sample Zoo: raytrace -1.671%, richards -0.061%, deltablue +0.160%.

## Remaining work

The full `FERROSCRIPT_OXC_NATIVE_STATS=assert` goal is not achieved. Deferred
script/preparation helpers still use Boa, alongside unsupported native syntax.
The baseline rejection selection (122 scripts, 244 variants) passed with
1,424 requests / 1,024 oxc / 400 Boa. That selection was derived from the old
full-corpus log and is not claimed to cover every current fallback.

Next groups: control flow, class/private shapes, optional chains,
destructuring assignment, eval and deferred script/preparation helpers.

Then migrate eager children (the BigInt-native-only child fixture still has its
creation fallback), and implement streaming wide call/new arguments before
removing the 64-argument guard. Full assertion, checkpoint gates, preparation
measurements, and full-corpus correctness remain for the integrator.

Integrator Test262 directories: `language/literals/bigint`,
`language/expressions/addition`, `language/expressions/generators`.

Additional integrator Test262 directories: `language/expressions/assignment`,
`language/expressions/compound-assignment`, `language/expressions/postfix-increment`,
`language/expressions/prefix-increment`.

Logical-assignment Test262: `language/expressions/logical-assignment`.

Template Test262: `language/expressions/tagged-template`,
`language/expressions/template-literal`.

Delete Test262: `language/expressions/delete`.
