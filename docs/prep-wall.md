# Preparation storage / default preparser reconciliation

Branch `agent/prep-wall`, starting at merge `17500d75` (main `30302a5f`).
This session fixes the merge's three type errors while retaining the default-on
preparser, compact names, dense body slots, and earlier buffer release.

## Changes and cost model

- Preparser accounting reads `direct::Bodies` directly through its placement
  lookup and value iterator. It does not reconstruct a hash map.
- Creation plans materialize `body_names::Names`, reserving their known binding
  count. Short ASCII names retain eight-byte entries; long/non-ASCII names move
  their existing CompactString into the fallback table rather than copying it.
  Names remain independently owned, with stable order and indices.
- The creation-plan oracle compares decoded name sequences without requiring
  representation equality or Debug on the compact storage.
- The JS name-storage regression captures seven/eight-byte ASCII, Unicode and
  heap-backed bindings through a returned closure.
- No bytecode ABI, serialized unit format or cache identity change.

The conversion runs once per materialized creation plan. Reserving removes
geometric entry growth; ownership transfer removes a long-name allocation/copy.
No cache, retained root or additional representation survives the request.
The previous lane's operand compaction, dense slots and early releases remain.

## Required checks

- `scripts/agent-cargo.sh test --lib`: **388 passed**, 20 ignored.
- Exact linked corpus, threshold 2, `FERROSCRIPT_CHECK_ENCODE=1`: **926 cases**,
  12,762 interpreter entries, 4,315 promotions, zero failures.
- Exact independent corpus, threshold inf, encode checking: **926 cases**, zero
  regressions and zero inherited failures; below-threshold native checks pass.
- `FERROSCRIPT_PREPARSE_STATS=1` release-probe smoke on the name-storage fixture
  exercises the changed accounting path successfully, including deferred bodies.
- Single ordinary JS name-storage regression: **1 passed**, unoptimized.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Use test filters **after `--`** with agent-cargo: its test execution forwards only
those arguments. The initial disk-full build was retried after deleting only its
failed incremental cache. An accidentally broad ignored-test run was stopped;
the counts above come from the subsequent exact selections.

Integrator Test262 directories: `language/expressions/function`,
`language/statements/function`, `language/statements/block`,
`language/literals/string`.

## Requested preparation measurements

Receipts and immutable probe snapshots: `target/prep-reconcile/`.
Reference copied from `/data/ferro-agents/probes/tier0_prepare-main`, identified
by the user as main 30302a5f; SHA256s are in `probes.sha256`.
Candidate snapshot: `tier0_prepare-final`. Release build, CPU 14, one compiler
thread, cached fixed runtime, seven interleaved source-cold samples.
`prepare-measure.py`: total only, instructions:u/cycles:u/page-faults.
`rss-measure-median.py` is a local copy of the existing wait4 helper that retains
raw samples and reports median RSS (the upstream helper reports minimum RSS).
All work/cache paths are absolute and inside this worktree.

| Workload | Median peak RSS KiB main -> branch | Median process minor faults |
| --- | --- | --- |
| print(0), fixed cost | 31,280 -> 31,484 (+0.7%) | 2,112 -> 2,100 (-0.6%) |
| base.js | 97,688 -> 93,632 (-4.2%) | 24,502 -> 23,735 (-3.1%) |
| TypeScript | 118,724 -> 116,044 (-2.3%) | 34,529 -> 33,641 (-2.6%) |

| Workload/config | Preparation instructions | User cycles | Preparation faults |
| --- | --- | --- | --- |
| base / CLI | +0.76% | +1.34% | -3.72% |
| base / Bowser | +0.77% | -3.98% | -4.84% |
| TS / CLI | +0.34% | +2.01% | -3.14% |
| TS / Bowser | +0.34% | -6.02% | -3.15% |

Process system time: base 45.43 -> 43.81 ms; TS 64.78 -> 63.74 ms.
Memory/fault savings survive the merge. Cycles are noisy across configurations;
these samples do not establish a speedup. No checkpoint/Zoo/perf gates were run.

## Optional page investigation and limits

The page uses dom-shim + base + the page benchmark, tiered policy, with fixed
engines cached (`--shared-engines`), nine runs per binary on CPU 14.
The scratch e2e collector adds cycles, wait4 faults and user/system time.
The supplied CLI reference and a controlled rebuild of main 30302a5f disagree:
13,589 versus 13,528 deferred bodies. The controlled rebuild and this branch both
have 13,528. All runs return the expected page output.

Supplied CLI -> branch, repeated after local builds finished: median wall
222 -> 258 ms, cycles 766M -> 894M, RSS 88,852 -> 112,348 KiB, faults
25,723 -> 24,998. This comparison has an unresolved baseline discrepancy.
Controlled main -> branch: wall 288 -> 268 ms, cycles 961M -> 942M, RSS
118,360 -> 111,328 KiB, faults 26,246 -> 25,006. Sequential samples on a shared
host are insufficient to attribute the wall/cycle difference.

A temporary preparation probe added getrusage at selected phase boundaries;
its source was restored exactly. Seven samples on the combined page:

| Phase (inclusive where nested) | User cycles M | Faults | System ms |
| --- | --- | --- | --- |
| Total preparation | 855 | 20,349 | 38.1 |
| Parse | 166 | 9,126 | 14.0 |
| Scopes | 103 | 2,757 | 4.0 |
| Catalog | 108 | 1,345 | 1.1 |
| Reachable emission | 129 | 1,664 | 2.0 |
| Direct setup | 53 | 3,798 | 5.0 |
| Direct placement (within setup) | 24 | 2,897 | 2.1 |
| Link | 10 | 1,360 | 1.9 |

The largest measured system-time cost is parsing, owned by agent/mem-prep.
No additional wall-time optimization was committed. Placement still copies body
code into packed data and grows relocation/data buffers; avoiding those copies
needs an output-sizing/direct-emission design and small/large payload checks.

Host ELF text is also larger: supplied probe 52.08 -> branch 59.59 MB; CLI
71.80 -> 79.27 MB. Most extra symbols are in unchanged jawsm generator code.
Rebuilding jawsm did not remove it; the controlled main CLI has 71.77 MB text.
This is a remaining code-size cost, separate from the measured live-data win.
Next: establish CLI reference provenance and repeat the page with matched
baselines; coordinate parse faults with mem-prep before broad placement work.
