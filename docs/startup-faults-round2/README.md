# Startup fault receipts and drivers

The report distinguishes the full a7789ecf-based/d780bbe3 study from the
nine-visit confirmation after merging origin/main at 8a942323. Raw perf data,
traces, logs and binaries stay in `target/startup-faults-round2/`.

- `attribution.json`: complete detailed baseline fault events and user callers.
- `attribution-primed*.json`: quiet, deliberately primed joint fault/cycle
  profiles. The off partition supplies the report's kernel table. Lost or
  throttled recordings are excluded; cycle estimates keep their actual periods.
- `primed5-*.json`: 51-visit paired CLI results before the final main merge.
- `stores5-*.json`: 31-visit N1/N2 retained-Module/full-teardown comparisons.
- `store-phase*.json`: 31 direct second-Store phase measurements, avoiding
  subtraction of process starts.
- `stores4-allocation.json`: supplemental seven-visit **untimed**, busy-host
  allocation probe; no wall/cycle claim.
- `steady5-*.json`: seven-visit native long-workload guard.
- `confirm-*.json`: independent 31-visit tiered fresh-zero negative control.
- `merged-*.json`: nine-visit confirmation on the merged tree, including two
  live Stores. These do not replace the earlier full kernel attribution.
- `phase-*`, `record-layout*`, `site-pages`, `priming*`, `syscalls`, `exit-clock`
  and `checks`: supporting ownership, fault, cache-state and validation evidence.

Run from the repository root, on this host with shared-bench installed. All
builds use the agent wrapper. Save a binary under a new path and do not modify
it after warming: native cache identities include executable metadata.
The basename `baseline` lets the attribution parser recognize the target.

```sh
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
mkdir -p target/startup-faults-round2/bin/repro
cp target/release/ferroscript target/startup-faults-round2/bin/repro/baseline
python3 docs/startup-faults-round2/measure.py --binary target/startup-faults-round2/bin/repro/baseline --label repro --variants old,fresh,mapped,all,populate --prepare
python3 docs/startup-faults-round2/prime.py repro target/startup-faults-round2/bin/repro/baseline
python3 docs/startup-faults-round2/measure.py --binary target/startup-faults-round2/bin/repro/baseline --label repro --variants old,fresh,mapped,all,populate --reps 31
python3 docs/startup-faults-round2/results.py repro
```

`measure.py` waits for a quiet window before every block; its time pass rejects
blocks above the host-busy limit. Counters/RSS/time are separate passes.
Use `--full-teardown --variants old1,all1,old2,all2` for retained-Module totals;
`old3/all3/old4/all4` also work. `steady.py` adds the two long workloads.
`store_phase.py` is the historical direct-page-2 driver; paths are explicit in
that file. `check.sh OUTPUT_DIR` runs the requested selected-target checks,
sequentially, with timeouts/logs and the wrapper's bounded scopes.

For attribution, point `attribute.py --binary ... --cache-label ...` at the
same warmed cache. `--kind full` adds strace and short user stacks;
`--kind faults` uses sparse deeper stacks. `--kind joint --cpu-only --quiet`
uses range-only logging, every software fault, and kernel-cycle samples with
fixed periods varied between recordings. `--old` disables the optimizations.
`--kind phases` records phase smaps; adding `FERROSCRIPT_LOAD_CLEAR_REFS=1`
provides reference upper bounds. Heavy smaps/export enumeration belongs only
in untimed diagnostics, never in a kernel-cost total or RSS timing pass.

`summarize.py KIND OUTPUT.json`, `smaps.py`, `phases.py`, `sites.py`,
`record_layout.py` and `tables.py` reproduce the compact tables from retained
raw inputs. Some are historical drivers with the cohort names used in this
report; inspect their path arguments before replacing checked-in receipts.
Do not normalize a new on-profile to an old off-counter budget. Native
artifact file cache must be primed equivalently before comparing faults/RSS.
No Test262 runner is invoked by these scripts.
