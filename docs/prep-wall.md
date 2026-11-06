# Preparation wall: merged memory lanes and cycle repeat

Branch `agent/prep-wall`; session starts at `31d93906` and merges `36c589e1`.

## Integration

Conflict resolution keeps both sides:
- The preparation probe retains repeated fresh realms and gains main's scope
  statistics, prefix/warmup controls and optional preparation-memory release.
- Bound descriptors retain the root `Arc<Program>`, with separate relocated free
  names and a cold native digest. Main's owned tables still share immutable
  function/batch vectors and compact capacities once. Rebinding flattens to the
  root; registry accounting conservatively includes that owner.
- The combined unit cache identity is
  `tier0-packed-retained-oxc-native-prep-pool-v73`.
- Main's descriptor-sharing regression now checks the bound root and mutates a
  detached owned copy to verify copy-on-write independence.

No new runtime optimization, cache, queue or root is added by the resolution.
The changed path retains the session-8 packed payloads and on-demand alias
storage alongside main's source borrowing, retained oxc resources and direct
relocation writes. Resident effects are not inferred from allocation traffic;
RSS/page-load/Zoo remain the integrator's work.

## Validation

Library: 364 passed, zero failures, 20 ignored.
Corpus filter: `oxc-,tier0-` (114 files), `FERROSCRIPT_CHECK_ENCODE=1`.
Both default and unoptimized JavaScript options are exercised by each corpus.

- Linked threshold 2: 228 cases, 3,981 interpreter entries, 1,785 compilations,
  zero failures.
- Independent threshold 2: 228 cases, zero unchanged-off failures/regressions.
- Independent infinity: 228 cases, zero unchanged-off failures/regressions;
  completed cases report no heat promotions/native contexts/first-call bodies.
- `git diff --check` and `scripts/agents.py check --path .` pass after the merge
  commit. The latter also passes with explicit base `36c589e1`. Before committing,
  it saw main's staged merge-queue change as protected; no lane edit was made.

Merge commit: `ac596c43`. Logs and scratch: `target/prep-wall/s9/`.

No checkpoint gate or Test262 run was performed in this lane.
Test262 selections for lane-check: `language/statements/function`,
`language/statements/variable`, `language/expressions/function`,
`language/expressions/assignment`, `language/expressions/object`,
`language/expressions/class`, `built-ins/Map`.

## Cycle comparison

Seven interleaved repetitions per source/binary, pinned to CPU 12, Bowser
configuration, one compiler thread, fresh source caches/Stores, cached fixed
runtimes. `perf stat` measures acknowledged `total` preparation windows with
`instructions:u,cycles:u,page-faults`; execution, fixed-runtime startup and I/O
are excluded. Reference is exactly
`/data/ferro-agents/probes/tier0_prepare-main-4452f9ca`. Compared both the saved
session-8 final binary (`31d93906` code at `e0ae6b5f`) and the merged release probe.
Sample order rotates across the three binaries. This lane's builds/tests had
finished; other host workloads remained active. Raw script, log and receipt:
`target/prep-wall/s9/cycles.py`, `cycles.log`, `cycles/results.json`.

| Source / binary | Least M cycles | Median M cycles | Median M instructions |
| --- | ---: | ---: | ---: |
| typescript.js / main-4452f9ca | 1954.775 | 2051.058 | 1621.041 |
| typescript.js / session 8 | 1746.723 | 1885.854 | 1408.021 |
| typescript.js / merged | 1747.147 | 1797.291 | 1400.491 |
| base.js / main-4452f9ca | 1163.582 | 1284.902 | 1006.491 |
| base.js / session 8 | 1109.262 | 1182.473 | 897.348 |
| base.js / merged | 1063.210 | 1200.428 | 895.466 |

Against the requested baseline, merged TypeScript improves least/median cycles
**10.62% / 12.37%**; base improves **8.63% / 6.57%**. Session 8 itself improves
TypeScript least/median **10.64% / 8.05%**, and base **4.67% / 7.97%**.
The reported TypeScript +12.3% minimum-cycle regression does not reproduce;
the evidence supports sampling noise, so no session-8 commit is reverted or
bisected. The original receipts also show lower session-8 TypeScript medians:
1666.330 -> 1571.355M and the separate repeat 1737.249 -> 1635.319M. Its lone
1397.814M baseline minimum caused the earlier +12.3% figure. Those old receipts
used the older session-8 reference, not the requested main-4452f9ca binary.

This repeat does not establish a quiet-host wall-time or RSS improvement. Sample
spread remains material (merged base has a 1868.099M-cycle outlier); report the
least and median rather than selecting a single favorable timing. No cycle
regression against the requested baseline remains to fix.

## Risks and next step

Global declaration ordering, packed name aliases and root-facts guards keep
correct general fallbacks and their existing equivalence tests. The merge adds
no intended JavaScript behavior change. Integrator: run lane-check and the merge
queue selections. Broader performance work should profile direct setup and root
emission rather than introduce another representation without measurements.
