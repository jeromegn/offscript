# Zoo comparison lane handoff

Tooling only; no engine, Test262, gate or agent-script changes.
Base after required merge: `3f98f19c` (`test262/trunk`).

## Deliverable

- `scripts/zoo-compare.py tools/run/report`: all 15 files / 17 Octane scores.
- Exact published March Zoo binaries, checksummed archives and executables:
  QuickJS-NG `610f849`, Hermes V1 `b616636`, d8 jitless `7b1520bec2`.
- Fresh-process default/tiered, cold/warm caches; rotated serial engine order;
  both CPU-lock locations; per-pair failures preserved; complete-set means only.
- `docs/zoo-comparison.md`: method, full results, limitations, quiet P-core recipe.

## First results

Frozen release CLI `ee320280`, Ryzen 7950X CPU 15, three measurements;
start load 26.19/23.68/25.91. Raw data: `target/zoo-compare/first/results.json`.
Six-score estimated means: default cold/warm about 1,920/1,910;
tiered cold/warm about 1,760/1,770. Published QuickJS-NG: about 1,078.
Full 17-score Ferroscript means are unavailable: zlib exceeded this run's
90-second budget in every configuration. Default tool/quiet-machine recipe
uses Zoo's 1,800-second timeout. This is not proof of incompatibility.
CodeLoad local: QuickJS 19,576, default cold 370, tiered cold 3,041.
SplayLatency local: QuickJS 9,467, default cold 3,853.

## Validation / next step

Eight Python integrity tests, exact-binary shell smoke tests, and checks of
all prepared sources against upstream transforms and expected score names.
Final focused CLI run verifies empty cold and populated warm script caches.
`scripts/agents.py check --path .` passes. Test262 directories: none.

Repeat with a current release CLI on a quiet Raptor Lake P-core, idle SMT
sibling and the full timeout. Read the report's measured Hermes/V8 ratio
errors before trusting forecasts. Profile CodeLoad and SplayLatency before
choosing engine changes; the scores identify gaps, not their causes.
