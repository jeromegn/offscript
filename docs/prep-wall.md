# Process startup: withdraw singleton scratch optimization

The previous submission, `9294cc69`, failed the integrator's page RSS gate:
**70,240 versus 65,844 KiB (+6.7%)**. This session's deliverable is to remove
that optimization, preserve its correctness coverage, and measure the rollback.
The <=4 ms CLI CPU / <=7 ms Bowser-probe wall targets remain unmet.

## Change and cost model

Restore `vendor/wasmtime/src/runtime/type_registry.rs` exactly to trunk's
implementation. Recursion-group registration misses again use a fallible
`TryVec` for temporary owned types. The proposed inline `SmallVec` removed
roughly 817 temporary allocations during a fixed runtime load, but grew the
module-registration stack frame from 456 to 584 bytes, changed generated code
and allocator traffic, and produced no repeatable CLI CPU benefit. The
reported RSS failure outweighs its approximately 0.4% startup instruction gain.

The rollback restores those temporary allocations and their original lifetimes;
it adds no persistent cache, retained capacity, roots, copies, or crossings
relative to trunk. Retained type identity, canonicalization, hashing and type
registry layouts match trunk. Module formats and lazy-unit identity do not
change. The previous borrowed-key and fast-hasher optimizations already on
trunk are preserved. Bowser needs the same rollback if it adopted `9294cc69`.

Keep `decoded_rec_groups_register_share_and_release_types`, which exercises
trusted native-artifact reload, recursive pairs, reference-bearing singletons,
reordered module indices, cross-module calls and release/re-registration.

## Measurement method

Raw scripts, outputs and binaries are under `target/startup-recovery/`.
Builds use `scripts/agent-cargo.sh`, its `test262` profile with release-equivalent
overrides: opt-level 3 for the root, dependencies and JAWSM, thin LTO, 16 codegen
units, disabled debug assertions and overflow checks. Build CPUs exclude 14/15.
Measurements use the CPU-14 flock, one compiler thread and warm runtime caches.
Peak RSS is collected with the RSS-correct `spawnrss` harness.

The matched pair shares source `6e9db3bf` except for the withdrawn runtime
patch: **inline** is the rejected implementation; **reverted** is the submitted
implementation. **Supplied main** binaries were copied from the published
`52039e5e` probes before measurement. Main comparisons also include intervening
trunk/build differences; only the matched pair isolates the rollback.

## Results and validation

Two randomized, interleaved 101-run CLI windows, medians in milliseconds:

| Window / metric | Inline | Reverted | Supplied main |
| --- | ---: | ---: | ---: |
| 1 wall | 8.950 | 8.947 | 8.764 |
| 1 CPU | 7.788 | 7.801 | 7.606 |
| 2 wall | 8.647 | 8.672 | 8.493 |
| 2 CPU | 7.615 | 7.616 | 7.441 |

CPU is the median of each sample's user+sys, not the sum of separate medians.
There is no repeatable CLI CPU benefit to retaining the inline optimization.
Its rollback restores startup instructions **29.191M -> 29.309M (+0.40%)**,
11 repetitions. Supplied main is 28.119M; the common matched-pair excess is
not introduced by this rollback. Whole CLI sizes are inline/reverted/main
84,775,320 / 84,797,864 / 85,788,312 bytes.

`vs-quickjs.py`, seven samples for every source and configuration, completed
for all three binaries. The Bowser one-line probe wall median / sum of user and sys medians are
inline **14.704 / 13.789 ms**, reverted **14.884 / 13.864 ms**, supplied main
**13.478 / 12.187 ms**. These sequential windows do not demonstrate a timing win.

A 21-round randomized page repeat, warm runtime and cold script units:

| Metric | Inline | Reverted | Supplied main |
| --- | ---: | ---: | ---: |
| Wall ms | 168.129 | 168.733 | 166.631 |
| CPU ms | 166.203 | 166.534 | 164.545 |
| Least peak RSS KiB | 66,088 | 65,468 | 65,856 |
| Instructions M (five separate cold runs) | 1,218.649 | 1,218.820 | 1,188.663 |

Reverted page RSS is **0.59% below supplied main** in this measurement.
The gate's 6.7% excursion did not reproduce in the matched pair; neither the
620 KiB matched-pair difference nor the 388 KiB main difference proves an RSS
win on this host. The runtime implementation is restored to trunk regardless.
Matched-pair page instruction difference is **+0.014%**, within observed noise.
Page stdout agrees exactly across all three binaries; stderr is empty.

`prepare-measure.py`, three repetitions, preparation instructions in millions:

| Source / config | Inline | Reverted | Supplied main |
| --- | ---: | ---: | ---: |
| base.js / CLI | 913.656 | 913.796 | 895.563 |
| base.js / Bowser | 913.697 | 913.633 | 895.472 |
| TypeScript / CLI | 1,377.172 | 1,377.096 | 1,351.649 |
| TypeScript / Bowser | 1,376.968 | 1,376.963 | 1,351.736 |

Matched-pair differences are below 0.02%. The common excess versus the supplied
main build also exists with inline storage. Preparation timing/cycles were
noisy, so no benefit is inferred from them. `rss-measure.py`, seven interleaved
samples: base.js main/reverted **61,904 / 61,768 KiB**; TypeScript
**86,156 / 85,764 KiB**. Inline/reverted: **60,616 / 61,396 KiB** and
**85,156 / 85,604 KiB**. These small changes do not establish an RSS effect.

Startup phase diagnostics, 31 warm CLI runs, mean user/sys milliseconds:

| Phase | Inline | Reverted |
| --- | ---: | ---: |
| Guest entry | 0.021 / 0.078 | 0.028 / 0.067 |
| Engine | 0.047 / 0.140 | 0.055 / 0.126 |
| Program native | 0.157 / 0.255 | 0.132 / 0.287 |
| Runtime native | 1.167 / 0.500 | 0.976 / 0.653 |
| Instantiate | 0.331 / 0.241 | 0.308 / 0.238 |
| Top level | 0.747 / 0.306 | 0.757 / 0.284 |
| Stores released | 0.060 / 0.041 | 0.057 / 0.040 |
| Command complete | 0.197 / 0.128 | 0.196 / 0.102 |
| Guest joined | 0.035 / 0.030 | 0.036 / 0.025 |

Instrumentation perturbs these phases; this is attribution, not a timing gate.
Runtime-native faults remain similar, **314.4 -> 315.8** per process.

The focused Rust test `decoded_rec_groups_register_share_and_release_types`
passes (1/1; 474 filtered out), built and run through the agent wrapper.
The restored registry file has the exact merged-trunk blob identity
`7b25d0bc4b084b6fd23e39e481869e7045874b32`.
`git diff --check` and `scripts/agents.py check --path .` pass.

No checkpoint gates, full corpora or full Test262 are run by this lane.
Suggested Test262 smoke for lane-check: `built-ins/Reflect/apply`.

## Remaining costs and next step

Runtime loading still clones signature/field buffers and builds registry
entries. The rollback does not address the process startup target. Previous
reservation/guard experiments did not show a repeatable worthwhile gain.
Prefer a measured reduction in retained/native metadata work over another
small temporary-allocation optimization. The integrator should rerun its
normal page RSS gate on the rollback before reconsidering this approach.
