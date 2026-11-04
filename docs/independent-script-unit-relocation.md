# Independent classic-script unit relocation

Lane: `agent/fix-independent-units`, based on `bf13b73b`.

## Cause and history

This is a defect in the position-independent script implementation introduced
by `e204842d` (Compile reusable script modules with link-time address imports,
2026-11-02). That commit added `snapshot_independent_script_unit` and changed
source-name operands from numeric addresses to symbolic immutable imports.
It did not adapt every consumer of those operands. The affected hoisting code
is identical at `b14156e7`, `e7d136fa`, `879a7cd3`, and this lane's base;
the lazy-selection and layout-record changes are not needed to reproduce it.
The introducing commit is established by the API/operand change and history;
the executable before/after reproductions below use `bf13b73b`.

A hoisted declaration of a new name in an independent script has this shape:

```wat
local.get $scope
global.get $fs_unit_data_NAME_ADDRESS
ref.null any
i32.const 4
call $declare_variable
```

The second operand is a canonical-name **address**, not a scope slot. Names
already in the runtime can still be `i32.const`, which is why a reduced test
using a common name such as `value` misses the failure. A non-simple parameter
list that needs a parameter environment (a capturing default or destructuring)
and body declarations creates a separate body environment. Hoisting initializes
each body var with `$fs_declare_body_var`, copying a same-named parameter. That
conversion asserted that the name was an `I32Const`; it also failed to
deduplicate symbolic names. No function splitting or large input is required.

Two other incomplete transitions caused wrong execution after removing the
panic:

* Several object/array pattern operands, for-in/of binding operands, template
  text addresses, and a derived-super write still emitted raw addresses.
  A preceding linked script changes their physical placement, exposing the
  error. Tagged private lexical keys must remain integers, so data relocation
  and pooled binding metadata now recognize only the unit's actual data range.
* `environments::rewrite` optimized a lookup by starting it past environments
  that cannot hold the name, but rebuilt the name from its analysis identity
  with `I32Const`. It discarded the relocation. This is the cause of both
  Mandreel's setup failure and TypeScript's execution failure. The resulting
  `ReferenceError: undefined` reflects a lookup/error message using an invalid
  address, rather than a missing JavaScript global named `undefined`.

## Changes

* `c54b40ed`: use the existing relocation-aware `i32_identity` for hoisting
  validation and var deduplication, preserving the original symbolic operand.
* `ee805528`: emit address operands through `data_address` on the remaining
  lowering paths; leave tagged lexical identities outside the unit data range.
* `a9d6c5d7`: preserve the original name operand when skipping environments.
  Borrow the last operand instead of materializing all call arguments again.
* `8ee6cc55`: exercise immediate execution and prelink-all/execute-in-order
  scheduling with ordinary native compilation through `Module::new`.
* `a62cf999`: keep the skipped-environment fixture usable in whole-module JS
  regressions: a sibling parameter with the same name forces general lookup,
  without the `eval` that the whole-module backend does not support.
* `5286634e`: borrow existing symbolic-address lookup keys, avoiding an owned
  `String` clone/allocation on every repeated address reference.
* `b82b6b02`: print the guest exception from a failed corpus entry, so expected
  host-environment failures can be compared with the CLI's report.

No runtime import contract or embedding API changed. The fixes retain link-time
address binding; replacing symbolic operands with their compile-time numbers
would hide the assertion and leave execution incorrect.

## Reproduction and regressions

`embedding::independent_tests` initializes one runtime/store, then snapshots,
compiles, natively compiles, links, and executes each classic script in order.
The three small regressions also run with stateful `compile_script_unit`, both
compiler configurations, and both scheduling orders:

* `tests/js/independent-parameter-body-vars.js`: capturing default parameters,
  destructuring, repeated body vars, arrow bodies and generators.
* `tests/js/independent-address-operands.js`: object/array binding and assignment
  patterns including rest, all for-in/of name forms, template text, and a
  derived-super named write after a prior script.
* `tests/js/independent-skipped-environment-names.js`: a retained lexical
  environment and general global lookup; reads, typeof and mutation.

The unmodified compiler reproduced the assertion for app-vdom's parts in order,
and YouTube base.js after dom-shim.js. It also reproduced the assertion on the
fresh-name parameter regression, and `ReferenceError: undefined` on the reduced
skipped-environment case. Logs are under `target/independent-*-before.log` and
`target/independent-skip-before.log`.

The ignored `independent_script_corpus` library test accepts a JSON list of
local source paths in `FERROSCRIPT_INDEPENDENT_PARTS`. Set
`FERROSCRIPT_INDEPENDENT_PRELINK=1` to link every script before executing any.
`FERROSCRIPT_INDEPENDENT_MODE=stateful` selects `compile_script_unit` instead.
The default uses independent snapshots and the shipping compiler options.

```sh
python3 scripts/prepare-independent-corpus.py --sources LOCAL_FETCHED_SOURCES \
  app-vdom tooling-marked tooling-terser tooling-typescript-transpile \
  octane-mandreel page-youtube-base page-youtube-all
FERROSCRIPT_INDEPENDENT_PARTS="$PWD/target/independent-corpus/app-vdom/parts.json" \
  scripts/agent-cargo.sh test --lib -- independent_script_corpus --ignored --nocapture
```

The preparer preserves the benchmark's part order and CJS wrappers. The
input-begin/data/input-end fragments are one complete script, with exactly the
assembler's newlines. Raw template fragments are not separate classic scripts.
The generated combined.js is the unmodified CLI assembler's reference, with
one benchmark iteration. Local fetched sources were read from Bowser's
`target/policy-inputs/src`; the YouTube sources were read from
`/data/ferro-agents/bench/youtube`. Neither source directory was changed.

## Corpus results

Reference: the release CLI built from `bf13b73b`, `run combined.js`.
Independent execution agrees on these exact digests:

| Workload | Digest |
| --- | --- |
| app-vdom | `283,327,682,109,7,16:1540:115:12:32774:2e0c6626` |
| tooling-marked | `in=96642 out=119834 hash=cfba8972` |
| tooling-terser | `in=80391 out=24602 hash=50fffe34` |
| tooling-typescript-transpile | `in=44619 out=39694 diagnostics=0 hash=f3d76992 ts=5.9.3` |
| octane-mandreel | `ok:1` |
| page-youtube-base | `object,object,object,undefined` |
| page-youtube-all | `object,object,object,object` |

The supported all-page recipe covers dom-shim, inline0/1/2, base, network,
scheduler, spf and intersection-observer, followed by the benchmark driver.
Supplemental checks cover webcomponents-sd and web-animations-next-lite after
the same inert DOM shim. Both compile, then throw the same exceptions as the
base's combined CLI execution: respectively `TypeError: Cannot read property
of null or undefined` and `TypeError: TypeError: Can't call a non-function
object`. These are failures with this shim in both execution modes; no complete
digest is claimed for either. Bowser also supplies its own DOM bindings, which
this capability-free library probe does not install.

All seven table rows were also rerun with normal Wasmtime native compilation
and **all entries linked before any script executed**, then compared
automatically with the base CLI digests. Every digest matches. Individual
native-prelink logs and generated parts remain in
`target/independent-corpus/WORKLOAD/`.

## Cost model

These changes run during compilation, once per affected declaration or emitted
operand. Hoisting still uses one bounded-to-the-function deduplication set;
symbolic names now avoid duplicate declarations just as numeric names do.
Repeated symbolic-address references also avoid the previous extra owned map
key clone: this is an allocation-traffic improvement, not a resident-memory
measurement.
The environment rewrite borrows and copies only the existing single operand,
without another operand-vector traversal/allocation. Address imports are shared
per virtual name within a module and live with that module; no new host cache,
guest wrapper, host/Wasm crossing, or unbounded queue is introduced. The normal
non-independent path emits the same numeric operands. Correct independent code
needs the previously missing immutable address imports; it cannot validly be
compared for speed with code that panics or computes the wrong result.

Expected benefit: restored independent compilation/execution and elimination of
duplicate symbolic var initialization. The release Zoo comparison checks normal
runtime instruction counts, compile work and output size. No claim of lower
resident memory is made from these compiler changes alone.

## Merge and correctness gates

`git merge test262/trunk` completed with `Already up to date.`: trunk was still
`bf13b73b`. The full gate was rerun afterwards on the final source:

```sh
FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test \
  --lib --test js_regressions --test pipeline --test retained --test buffers \
  --test modules --test cli --test benchmark
```

All passed: library 265 (15 intentionally ignored), JS regressions 576
(288 scripts in both configurations), pipeline 9, retained 6, buffers 5,
modules 20, CLI 12 and benchmark 4. The first broad run caught an unsupported
dead-eval test fixture; `a62cf999` corrected it, focused checks passed, and the
entire final gate above passed. The original source reduction with eval and
the corrected sibling-shadow reduction both fail on the saved base binary.

Both before and after the merge command:

* Shipping stratified Test262 sample: **559/559** variants, 302 files.
* Unoptimized stratified sample: **559/559** variants, 302 files.
* Shipping `language/statements/variable`, `language/statements/function`,
  `language/global-code`: **1,167/1,167** variants, 671 files.

All Test262 runs used `scripts/agent-test262.sh`, with
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` for the shipping runs. The base release
also passed every shipping selection, with zero per-variant status changes.
Shipping measurements were recorded through `scripts/test262-progress.py
record` in the two new files under `tests/test262-progress/`, not in the
shared ledgers. `python3 scripts/agents.py check --path .` and
`git diff --check` pass.

## Release performance gates

The base and candidate were built with `scripts/cargo.sh build --release` in
separate target directories inside this worktree (the explicit release-build
exception in the task). The base compiler was built before any production
source edits; the added probe was behind `cfg(test)`. Its output was moved
inside `target/release-base` after the build; the candidate is in
`target/release-candidate`.

Every comparison uses the requested command, with no budget override:

```sh
python3 scripts/perf-gate.py \
  --ferro "$PWD/target/release-candidate/release/ferroscript" \
  --reference "$PWD/target/release-base/release/ferroscript" \
  --cpus 14,15 --repetitions 1
```

The pre-merge and first post-merge runs both pass the tool. All seven outputs
(minimal plus six Zoo workloads) are byte-identical to the base in both runs.
The first post-merge runtime instruction changes range from -0.00281% to
+0.00136%; compile instruction changes range from -0.01155% to +0.00062%.
String-append scaling is 3.99953 for 4x the append count.

Wall-clock scores and compile CPU times are noisy: in that run the scores
range from -13.68% to +16.99%, and Richards compile CPU rises 17.27%, despite
its identical Wasm, +0.00107% runtime instructions and -0.00896% compile
instructions. The earlier run instead has Richards compile CPU -22.81% and
score +6.19%. These timings are not evidence of changed runtime work. A further
comparison after this lane's regression processes finish is recorded in the
receipt with both earlier attempts; it does not discard their noisy results.

That final comparison passes, including the stricter 5% score/15% compile-time
limits in AGENTS.md: worst score change **-1.55%**, largest compile CPU growth
**+3.50%**, largest compile-instruction growth **+0.01545%**, output growth **0**.
All seven Wasm SHA-256 hashes still match the base exactly. String-append
scaling is **3.99986**. Runtime instruction measurements from that replay:

| Zoo workload | Base instructions | Candidate instructions | Change |
| --- | ---: | ---: | ---: |
| RayTrace | 1,762,644,373 | 1,762,637,245 | -0.00040% |
| Richards | 1,094,314,521.5 | 1,094,300,174.5 | -0.00131% |
| Navier-Stokes | 2,276,529,077.5 | 2,276,530,292 | +0.00005% |
| DeltaBlue | 1,382,125,078 | 1,382,134,560 | +0.00069% |
| Splay | 1,124,988,278.5 | 1,124,991,180 | +0.00026% |
| Crypto | 1,320,645,856.5 | 1,320,551,564.5 | -0.00714% |

The half-instruction values come from the gate's median/subtracted counts.
No runtime speedup or resident-memory reduction is claimed. The practical
result is correct independent execution, with normal code generation unchanged.

The compact [verification receipt](benchmarks/independent-script-units-2026-11-04.json)
records all seven digests, every part's hash, both supplemental shim failures,
the full Rust/JS and Test262 counts, and all three release performance attempts.
The final candidate release executable has SHA-256
`d15fe2cc1a104d8235ce3119a2ab8c3e33dc4fcda39c038b046eb6553bd07433`;
the base's is
`1c05e96a6f74e57fdc531d9b6cd2691b7237c1fd40ae62e2ebc418d3fc884af6`.
