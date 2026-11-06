# Preparation wall: merge main for landing

Branch `agent/prep-wall`; session 5 head `92e2077b` merged with main
`d87b2531`. This session only reconciles the two series for integration.

## Resolution

- Keep session 5's compact deferred plans, borrowed catalog keys, inline name
  cache, shared immutable leaf metadata, direct `SiteClosure` factory calls,
  and bulk leaf headers.
- Keep main's cold-cache nonce in
  `direct_lazy_bodies_keep_bytecode_until_tierup`.
- Apply main's contextual computed-key guard to `function_plan`: contextual
  methods keep eager bytecode; standalone methods keep compact deferred plans.
- Append synchronous-resource opcodes after `SiteClosure` in both enum and
  runtime dispatch, with matching instruction lengths. Keep main's resource
  scope cleanup and independent-corpus assertions.
- Combined cache identity: `tier0-direct-bulk-leaf-resources-v68`.

## Cost and compatibility review

No additional process cache, ownership copy or retained root is introduced by
conflict resolution. The contextual-key scan borrows the AST and runs only for
computed keys. Resource-free scopes emit no resource instructions. Resource
owners retain their necessary stack and cleanup semantics; async/per-iteration
resource owners keep the existing fallback. Site closures still call the shared
factory directly; compact leaf headers still use one aligned bulk allocation.

Session 5 measured Bowser preparation at 1005.445M instructions for base.js,
1619.439M for TypeScript and 3.696M for dom-shim. Its compile-only peak RSS
fell from 157.25 to 135.61 MiB for base.js and 190.88 to 171.73 MiB for
TypeScript. This merge does not independently remeasure RSS or runtime heap.

## Validation

Logs and raw receipts: `target/prep-wall/merge-main/` (uncommitted).

- Full linked tier-0 corpus, default/unoptimized: 786 cases at each threshold;
  infinity with `FERROSCRIPT_CHECK_ENCODE=1`, zero failures; threshold 2,
  zero failures (3,597 native compilations).
- Full ignored independent corpus at infinity and 2: 786 cases each,
  zero regressions and zero unchanged off failures. Infinity assertions pass.
- Full `scripts/agent-cargo.sh test --lib`: 350 passed, zero failed, 19 ignored.
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Preparation measurement

One `bench/tier0/prepare-measure.py --phases=total --details=none` run, three
repetitions, CPU 12, one compiler thread, cached fixed runtime, fresh per-source
cache. Release probes: session 5 `bulk-headers` versus merged `candidate`.
The wrapper's `rustc --release` entry point built the candidate under shared
build slot 0 and a 4-GiB systemd scope. No agent scripts were changed.
Table: Bowser medians, millions of user instructions. CLI total was
1152.546M -> 1154.078M (+0.13%); CLI TypeScript 1620.118M -> 1621.547M (+0.09%).
Wall times on the shared host are secondary; RSS was not rerun.

| Source | Session 5 | Merged | QuickJS-NG |
| --- | ---: | ---: | ---: |
| base.js | 1005.605 | 1006.834 | 1587.878 |
| dom-shim.js | 3.697 | 3.701 | 2.460 |
| inline0.js | 51.278 | 51.291 | 137.039 |
| inline1.js | 12.886 | 12.900 | 36.895 |
| inline2.js | 2.577 | 2.580 | 4.822 |
| intersection-observer.min.js | 2.183 | 2.192 | 3.165 |
| network.js | 6.397 | 6.402 | 9.077 |
| scheduler.js | 3.663 | 3.668 | 5.139 |
| spf.js | 17.712 | 17.721 | 25.448 |
| web-animations-next-lite.min.js | 18.299 | 18.304 | 35.321 |
| webcomponents-sd.js | 28.296 | 28.322 | 45.752 |
| typescript.js | 1620.273 | 1621.455 | 2250.812 |
| **YouTube sum** | **1152.594** | **1153.915** | **1892.995** |

The merge retains session 5's preparation gains: the Bowser YouTube total moves
+0.11% and TypeScript +0.07% against the same-run reference. These small deltas
do not establish a separate performance change. Dom-shim still exceeds QuickJS;
source ownership, canonical keys, root emission and link registration remain
costs. No runtime heap or resident-memory improvement is claimed for the merge.

## Integrator selections and next step

Test262: `language/expressions/function`, `language/expressions/object`,
`language/expressions/arrow-function`, `language/expressions/class`,
`language/eval-code`, `language/global-code`, `language/statements/using`,
`language/statements/for`.

No Test262 or checkpoint gates were run in this merge session. The integrator
runs lane-check and lands the merge. Remaining semantic risks are the existing
native fallbacks for unsupported resource owners and deferred range context;
those need the broader integration selections above. The pre-existing
Cargo.lock ordering edit remains uncommitted.
