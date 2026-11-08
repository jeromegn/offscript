# Startup CPU and fault accounting

Branch `agent/prep-wall`, based on `test262/trunk` at `72d20271`.
The <=4 ms CLI CPU / <=7 ms Bowser probe wall targets remain unmet.
This session delivers startup phase measurements, not a new runtime policy.

## Change

`FERROSCRIPT_LOAD_CPU=1` reports each phase's wall time, process user/sys CPU,
and minor faults, without scanning mappings or refreshing allocator statistics.
The CLI also marks guest-thread entry, command completion and guest-thread join.
`FERROSCRIPT_LOAD_TIMINGS=1` retains the existing RSS line format consumed by
`scripts/bench.py` and adds the CPU/fault line. Mapping inspection has its own
`memory report` phase. Each next phase starts after reporting, so diagnostic
work is excluded from its wall/CPU/fault delta; total wall still includes it.

CPU/fault counters use Unix `getrusage(RUSAGE_SELF)`, including worker threads;
unsupported platforms report zero counters. Disabled diagnostics perform no
resource queries, mapping reads, allocator queries or state initialization.
The new state is three counters in the existing bounded static timing state.
There are no new runtime caches, guest allocations, transport copies or roots.
The ordinary runtime, reservations, guards, allocator policy and cleanup stay
unchanged. No artifact format or cache identity changes. Bowser needs no engine
configuration change; embedders can use the new diagnostic flag and phase API.

Example (use a previously warmed runtime cache):

```sh
FERROSCRIPT_LOAD_CPU=1 target/release/ferroscript run --tiered target/startup-reserve/print.js
```

The counters begin after loader/early allocator setup and end before process
exit; they do not replace whole-process wait4/spawnrss measurements. Diagnostics
perturb scheduling and allocation reuse, so use them for attribution, not gates.

## Phase evidence

Release CLI, CPU 14 under its shared flock; 51 warm-cache print(0) runs.
Means in milliseconds; user/sys partitions vary substantially between runs.

| Phase | Wall | User | Sys | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| Guest-thread entry | 0.091 | 0.026 | 0.063 | 18.9 |
| Engine / CLI setup | 0.114 | 0.038 | 0.076 | 36.2 |
| Program native | 0.284 | 0.134 | 0.146 | 41.8 |
| Runtime native | 1.490 | 1.060 | 0.411 | 313.3 |
| Instantiate | 0.492 | 0.298 | 0.188 | 89.5 |
| Top level / linking / initialization | 0.943 | 0.704 | 0.226 | 158.4 |
| Stores released | 0.096 | 0.059 | 0.037 | 2.5 |
| Command complete | 0.278 | 0.188 | 0.086 | 0.0 |
| Guest-thread joined | 0.053 | 0.035 | 0.018 | 1.0 |

The old memory report alone measured 1.71 ms CPU and 71 faults in one diagnostic
run, previously charged to store release. It is absent from CPU-only mode.

A baseline `perf record -e page-faults:u -c 1 --call-graph fp
--user-callchains` capture has 1,225 faults, 319 at loader relocation. Remaining
leaf sites include funcref initialization (29), module deserialization (25),
type-slice cloning (23), string-pool decoding (19), and type registration (17).
These are faulting instruction sites, not uniquely attributed allocation bytes;
this ordinary release build does not provide complete Rust caller chains.
Loader/file-backed memory was not optimized.

## Rejected tuning

All knobs below were temporary and are removed. Randomized, interleaved 101-run
windows on locked CPU 14, warm runtime caches; CLI print(0) medians:

| Reservation experiment | Wall ms | CPU ms |
| --- | ---: | ---: |
| Default | 8.698 | 7.543 |
| 64 MiB reservation, 16 MiB growth | 8.419 | 7.350 |
| 64 KiB guard | 8.672 | 7.415 |
| Small reservation and guard | 8.463 | 7.341 |
| Explicit traps, zero reservation/guard | 8.785 | 7.547 |

The ~0.2 ms differences do not justify altered bounds-check generation or
memory-growth tradeoffs. Disabling allocator background threads saved 0.140 ms
CPU; limiting them to one saved 0.104 ms. One arena saved 0.025 ms; a larger
thread cache cost 0.132 ms. No allocator policy change is retained.
Skipping guest TLS destruction via process exit also failed: normal / early
exit wall **7.626 / 7.652 ms**, CPU **6.723 / 6.731 ms** (101 interleaved runs).
Normal TLS teardown is already cheap; explicit process exit is removed.

## Validation and remaining work

Artifacts and raw measurements are under `target/startup-reserve/`.
Same-source control is the unmodified merged head. Supplied main binaries are
`/data/ferro-agents/probes/{ferroscript-main,tier0_prepare-main}`.

First disabled-diagnostic window, 101 randomized interleaved runs:
control / candidate / main CLI wall **7.822 / 7.359 / 7.816 ms**, CPU
**6.896 / 6.416 / 6.887 ms**. This timing gap is not attributed to an optimization:
whole-process instructions are **28.097M / 28.113M / 28.096M** (21 repetitions).
CLI size increases 9,344 bytes. Small-process RSS is noisy; no RSS win is claimed.
A second 101-run window gives control / candidate / main wall
**8.343 / 8.281 / 8.317 ms**, CPU **7.303 / 7.232 / 7.273 ms**: the apparent
first-window gain does not repeat. No startup speedup is claimed.

Page instructions, three cold-script/warm-runtime runs: main **1,194.761M**,
candidate **1,194.860M** (+0.0083%). The seven-run vs-QuickJS window gives
main / candidate / QuickJS page wall **178 / 177 / 178–179 ms**. Candidate
Bowser print(0) remains **13 ms** wall versus QuickJS **2 ms**.

`prepare-measure.py`, CPU 15, three repetitions, Bowser preparation instructions:
base.js **901.333M -> 901.429M** (+0.011%); TypeScript
**1,355.718M -> 1,355.684M** (-0.003%). CLI windows also differ below 0.01%.
`rss-measure.py`, CPU 15, seven interleaved repetitions, main -> candidate least
peak KiB: base.js **65,328 -> 63,436**, TypeScript **89,496 -> 87,380**.
These gaps are within host noise; the earlier vs-QuickJS window had the opposite
RSS ordering. A discarded RSS run used a relative cache path and recompiled the
runtime. Only the absolute-path, warmed-cache repeat is used here.

The existing CLI regression
`run_runs_several_scripts_as_a_page_of_cached_script_units` passes. Direct smoke
checks preserve exact stdout with diagnostics off and in both diagnostic modes;
the disabled stderr is empty, CPU-only output has no mapping/RSS report, and
legacy `scripts/bench.py` RSS regex parsing succeeds. `git diff --check` and
`scripts/agents.py check --path .` pass. No checkpoint gates/full corpora run.
No JS semantics changed; suggested Test262 smoke: `built-ins/Reflect/apply`.

Next: investigate allocation/copy work in native runtime metadata loading,
now the largest measured phase. Preserve arbitrary Wasmtime types and artifact
compatibility. Profile a specific representation before changing it; smaller
reservations and skipping thread cleanup do not offer the required gain.
