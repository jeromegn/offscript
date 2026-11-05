# Native destructuring hoisting and mapped arguments

Ports only the native compiler changes from `0f4a2d2e` to main at
`2b9cca96`; no tiering support is involved.

A conditional default or computed key in an object `var` pattern could put
control flow inside `$declare_variable`'s arguments. Hoisting then missed its
canonical four-argument declaration, leaving a block's `var` unavailable in the
function scope when binding optimization was disabled. Pattern translation now
moves such a value into a temporary local before emitting the declaration and
clears the temporary reference afterward. Unconditional patterns, lexical
bindings, and assignments keep their existing instruction sequences.

A hoisted `var` can also precede a same-named parameter in environment metadata.
The binding's stored flags then identify a `var`, allowing localization to
remove the cell shared with mapped arguments. Environment planning now collects
parameter IDs from the root prologue once and preserves those cells too.

## Reproductions

Both scripts have exact stdout generated with Node v26.13.0 from
`/data/ferro-agents/trunk/target/tools/node-v26.13.0/bin/node`.

- `tests/js/native-hoisting-pattern-default.js` reads a hoisted binding before
  its block, initializes it with a default referring to a block lexical, and
  returns a closure reading it. It also checks a conditional computed key.
  Before the fix, `unoptimized` threw while reading `old`; `default` passed.
  The expected output is `undefined`, `42`, and `17` on separate lines.
- `tests/js/native-hoisting-mapped-parameter.js` redeclares a parameter through
  array/object `var` patterns and checks updates in both directions through an
  arguments alias. Before the fix, `default` printed `9 1`, `9 12`, and
  `15 12` for the array case instead of `9 9`, `12 12`, and `15 15`;
  `unoptimized` passed.

After the fix, both scripts pass in both configurations (four cases).
Pre-fix and post-fix logs are in `target/native-hoisting-scratch/`.

## Cost and retention review

Pattern translation scans each `var` value's existing instruction list once
for control flow. It moves instructions into the result without cloning the
value list. Only affected conditional patterns gain a reference local and its
set/get/clear instructions. The clear avoids retaining an initializer result
through that temporary after assignment; the required binding still owns its
value. No new host/Wasm crossing or guest allocation is introduced by saving
the value.

Mapped-function planning scans the operation list once, builds a set bounded
by its parameter count, and performs set lookups while choosing bindings to
localize. The set lives only for planning that function; unmapped functions
use an empty set without allocation. Preserving mapped cells is necessary for
observable aliasing; their existing environment lifetime remains unchanged.
These are cost-model observations, not measured speed or resident-memory gains.

Reference and candidate compilers emitted byte-identical Wasm for a minimal
program, a control with ordinary destructuring, lexical defaults and mapped
arguments, and all six performance-gate Zoo workloads (`raytrace`, `richards`,
`navier-stokes`, `deltablue`, `splay`, `crypto`). The minimal module remains
968,954 bytes. Full comparisons, sizes and SHA-256 hashes are in
`target/native-hoisting-scratch/wasm-comparison.json`. The release performance
gate was skipped under the requested byte-identity exemption. The two affected
regressions grow by 9 and 162 bytes respectively in default-mode Wasm
(970,561 to 970,570 bytes for the hoisting case; 971,099 to 971,261 for
the mapped-parameter case). These sizes include the full runtime.

## Validation

- Optimized Test262 stratified sample: 559/559 variants passed.
- Unoptimized Test262 stratified sample: 559/559 variants passed.
- Optimized Test262 selection: 1,730/1,730 variants passed across
  `language/statements/variable`, `language/function-code`,
  `language/arguments-object`, `language/expressions/assignment/dstr`, and
  `language/statements/block`.
- All selected variants were present in the recorded `2b9cca96` trunk statuses;
  no passing variant regressed. Shipping results were recorded using
  `scripts/test262-progress.py record`; the unoptimized sample is kept only
  as a local report, since that command excludes unoptimized measurements.
- Full native gate passed with `FERROSCRIPT_JS_VARIANTS=default,unoptimized`:
  `scripts/agent-cargo.sh test --lib --test js_regressions --test pipeline
  --test retained --test buffers --test modules --test cli --test benchmark`.
  JavaScript: 604 passed; library: 299 passed, 15 ignored; integration targets:
  pipeline 9, retained 6, buffers 5, modules 20, CLI 12, benchmark 4 passed.
  Complete output: `target/native-hoisting-scratch/native-gate.log`.
- Exact Node stdout comparisons, `git diff --check`, and
  `python3 scripts/agents.py check --path .` passed.
