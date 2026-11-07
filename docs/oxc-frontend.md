# Oxc frontend lane

Branch: `agent/oxc-frontend`; nothing pushed. Session starts with merge
`b3650827` of `test262/trunk` (`93b7f68d`). Preserve the lane's compact
relocation decoder and run-based validation alongside trunk's fused encoder.

## Deliverable

Tiered direct and indirect eval roots without functions or classes now use
Oxc's checked declaration/completion lowerer. They skip the compatibility
catalog's body emission, Boa parsing, interning and scope construction. The
existing eval recipe/data entry still handles execution, caller environments,
configurable declarations, strictness, completion and release bookkeeping.
Threshold zero and ordinary eager eval retain their existing paths. The frontend
cache tag is `oxc-tiered-leaf-eval-v5`; the shared wire tag remains trunk's v109.

The source filter skips common factory syntax without allocating or parsing it.
Comments/strings can conservatively fall back. The checked catalog also excludes
shorthand methods/accessors; these may incur a speculative Oxc parse before the
existing general path. Native syntax limitations retain that fallback. Early
syntax errors remain SyntaxErrors. The new path uses the existing bounded
preparation arena pool and introduces no cache, source copy or persistent root.

This is a partial contextual-eval migration. Boa is still linked, and the shared
JAWSM AST/interner and vendor crates remain. Evals containing callables still
need the compatibility creation outliner and its native-helper/context setup.
Existing value/expression eval fast paths continue to precede unit compilation.
The common native unit passes remain a substantial cost for small cold evals.

The branch also carries the earlier Oxc dynamic-constructor migration
`d8dd4932` and relocation recovery commits, which remain outside current trunk.

## Validation

- Library: 434 passed, 21 ignored, zero failures.
- `oxc-tiered-leaf-eval`: both ordinary whole-module variants pass.
- Encode-checked linked corpus, threshold 2: eight variants, 109 interpreter
  entries, 15 compilations, zero failures.
- Independent corpus, infinity: eight variants, zero regressions, heat
  promotions, first-use native contexts or first-call native bodies.
- Corpus filter: `oxc-tiered-leaf-eval,tier0-eval-expressions,tier0-direct-eval`.
  It also includes `tier0-direct-eval-retention` through substring matching.
- New coverage includes strict/sloppy declarations, configurability, lexical
  conflicts/privacy, arguments, caller mutation, `with`, exceptions, completion,
  nested eval, `new.target`, super properties and callable fallback syntax.
- Test262 `built-ins/eval` and `annexB/language/eval-code`: 490/490 at each
  optimizer setting, with `FERROSCRIPT_TIER_THRESHOLD=2`.
- Protected-path check and `git diff --check` pass. An initially misplaced test
  filter started other ignored tests; it was stopped and excluded. Only the
  exact filtered corpus reruns above are validation receipts.

## Measurements

Receipts are under `target/oxc-session40/`. All measurements use the shared CPU
15 lock; three interleaved instruction samples and seven preparation memory
samples. Release builds use `scripts/agent-cargo.sh rustc --release` under an
explicit host build-slot lock and memory/CPU limits. Supplied `*-main` probes
still resolve to `8d575829`, rather than the newer main named in the brief.

The final preparation comparison confirms the original +2.60%/+2.29% regression
remains recovered. These whole-branch deltas include intervening trunk changes;
leaf eval does not run during these preparation workloads.

| Bowser preparation | Instructions main / lane | Least peak KiB main / lane | Faults main / lane |
| --- | ---: | ---: | ---: |
| print(0) | — | 31,844 / 35,128 | 2,166 / 2,132 |
| base.js | 872.14M / 860.82M (-1.30%) | 71,492 / 74,880 | 18,031 / 17,904 |
| TypeScript | 1,323.17M / 1,308.93M (-1.08%) | 97,420 / 98,248 | 25,201 / 25,210 |

Use the `rss-verified` receipt. The discarded `rss-final` invocation used a
relative work/cache path and rebuilt the runtime; `rss-measure.py` needs an
absolute `--work`. No startup/preparation RSS improvement is claimed.

Isolated against `b3650827`, including identical compiler configuration and
cold script/dynamic units with warm runtime caches:

| Eval workload | Instructions before / after | Median faults before / after |
| --- | ---: | ---: |
| indirect, 256 declarations | 129.81M / 124.95M (-3.74%) | 3,140 / 3,102 |
| indirect, 2,048 declarations | 280.57M / 241.17M (-14.04%) | 5,101 / 4,825 |
| direct, 256 declarations | 132.16M / 127.28M (-3.69%) | 3,162 / 3,104 |
| direct, 2,048 declarations | 295.30M / 255.36M (-13.53%) | 5,781 / 5,537 |

The 160-small-eval workloads change instructions by -0.10% (indirect) and
-0.14% (direct). Method/factory fallback workloads change by +0.07%/+0.04%.
Large-eval median RSS falls 1.4–1.8 MiB, inside host noise; no RSS win is claimed.
Whole-process CPU/cycle samples were noisy, so no small-eval CPU gain is claimed.
CLI `.text*` totals 47,947,328 bytes: +11,424 versus the isolated merged baseline,
-404,736 versus supplied main. This is a migration step, not a vendor deletion.

Final `vs-quickjs.py`, seven runs, CPU 15 (least RSS, median faults):

| Workload | Wall s lane / QJS | Peak MiB lane / QJS | Faults lane / QJS |
| --- | ---: | ---: | ---: |
| print(0) preparation | .015 / .002 | 31.6 / 15.6 | 2,160 / 232 |
| base preparation | .173 / .167 | 72.7 / 35.0 | 17,900 / 8,604 |
| TypeScript preparation | .264 / .246 | 96.0 / 66.2 | 25,212 / 16,637 |
| page | .194 / .182 | 64.5 / 35.1 | 16,279 / 8,651 |

## Integration and next step

For this step select Test262 `built-ins/eval` and `annexB/language/eval-code`.
The inherited constructor step additionally needs `built-ins/Function` and
`built-ins/GeneratorFunction`. Earlier frontend commits also need
`language/statements/debugger`, `annexB/language/expressions/assignmenttargettype`,
`language/statements/class`, `language/expressions/tagged-template`,
`language/module-code` and `language/expressions/dynamic-import`.

Next port callable eval's creation outliner/native helpers and contextual lazy
selection, retaining interpreter-only behavior at infinity. Then remove the
scope/shell adapter, migrate shared JAWSM AST/interner types and delete Boa's
vendor crates/Cargo entries. Routing callable eval through eager Oxc would
violate the threshold contract. The pre-existing threshold-zero top-level arrow
`new.target` issue in `tier0-eval-function-environments.js` remains outside this
step.
