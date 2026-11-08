# Process startup: inline recursion-group scratch storage

Based on `test262/trunk` at `bf7a77b7`; branch `agent/prep-wall`.
The <=4 ms CLI CPU / <=7 ms Bowser-probe wall targets remain unmet.
This is a small instruction/allocation improvement, not a CLI timing win.

## Change and cost model

Wasmtime native-module loading canonicalizes each newly registered recursion
group twice, retaining separate hash-consing and runtime forms. The latter
previously required a temporary heap vector even for a single type. Keep that
single mutable type inline in a local `SmallVec`; larger groups transfer the
existing fallibly allocated vector into it without copying its allocation.
Host-created singleton types use the same inline representation.

The cached runtime inspected has 818 recursion groups: 817 singletons and one
pair. Each singleton registration miss now avoids one temporary allocation and
free. Duplicate groups still take the existing borrowed-key lookup path;
signature/field deep copies and retained registry entries remain unchanged.
All fallible cloning still precedes registry mutation, and partial-registration
rollback and iterator destruction retain their existing behavior.

The temporary container occupies more stack space than a three-word vector;
it introduces no persistent cache, capacity, roots, or new host/Wasm crossings.
Generated module-registration stack reservation is 456 -> 584 bytes; the
host-singleton path is 584 -> 600 bytes. Combined code for those two functions
grows 265 bytes, while total CLI size decreases as reported below.
Retained registry layouts, hashing, type identity, and serialized formats do not
change. No lazy-unit identity bump is needed; the existing source-derived build
identity invalidates native runtime caches. Bowser must carry the Wasmtime
patch; no engine configuration or final-link changes are required.

## Measurements

Raw data/scripts: `target/startup-metadata/`. Measurements use the shared
CPU-14 or CPU-15 flock, single-threaded compiler settings, and warm native
runtime caches. Builds use `scripts/agent-cargo.sh` with release-equivalent
settings in its `test262` profile: opt-level 3 (including dependencies and
JAWSM), thin LTO, disabled debug assertions/overflow checks, 16 codegen units.
Build CPUs exclude measurement cores. No target-dir or wrapper override.

The same-source control is unmodified `bf7a77b7`. The supplied main binaries
resolve to `72d20271`, so comparisons with them also include intervening trunk
and build-configuration differences. Only control/candidate isolates this patch.

Two randomized interleaved 101-run CLI `print(0)` windows, medians in ms:

| Window / metric | Control | Candidate | Supplied main |
| --- | ---: | ---: | ---: |
| 1 wall | 9.010 | 8.979 | 8.740 |
| 1 CPU | 7.921 | 7.951 | 7.654 |
| 2 wall | 9.008 | 8.985 | 8.584 |
| 2 CPU | 7.943 | 7.887 | 7.556 |

CLI instructions: **29.311M -> 29.193M (-0.40%)**, 21 repetitions.
An 11-round randomized counter repeat confirms **29.311M -> 29.194M**.
User cycles are noisy: +6.2% in the sequential window, -4.1% in the randomized
repeat; no cycle or CLI CPU improvement is claimed. Minor faults rise from
about 1,300 to 1,311. CLI file size falls 22,184 bytes (0.026%).

Two randomized interleaved 51-run Bowser-config `print(0)` probe windows:

| Window / metric | Control | Candidate | Supplied main |
| --- | ---: | ---: | ---: |
| 1 wall ms | 16.565 | 16.058 | 15.622 |
| 1 CPU ms | 15.204 | 14.731 | 14.459 |
| 2 wall ms | 14.893 | 14.697 | 14.300 |
| 2 CPU ms | 13.766 | 13.639 | 13.278 |

The repeated probe gain is modest: 0.20–0.51 ms wall and 0.13–0.47 ms CPU.
The probe repeatedly loads fixed metadata within its process, so this does not
predict an equally large saving for the CLI's single runtime load.

`vs-quickjs.py` ran all workloads for control, candidate, and supplied main.
Its sequential page windows were noisy; a 15-round randomized interleaved page
repeat gives control/candidate/main wall **190.504 / 188.448 / 193.077 ms**, CPU
**186.504 / 186.051 / 190.435 ms**, least RSS KiB **66,032 / 66,012 / 65,040**.
Cold-script/warm-runtime page instructions (three runs): control/candidate/main
**1,225.032M / 1,224.891M / 1,194.646M**. Patch delta: **-0.012%**.

`prepare-measure.py`, CPU 15, three repetitions; control -> candidate:

| Source / config | Preparation instructions M |
| --- | ---: |
| base.js / CLI | 920.632 -> 920.606 |
| base.js / Bowser | 920.608 -> 920.789 |
| TypeScript / CLI | 1,381.129 -> 1,381.105 |
| TypeScript / Bowser | 1,380.958 -> 1,381.090 |

All patch deltas are below 0.03%. Supplied-main Bowser instructions were
901.425M / 1,355.478M for base.js / TypeScript; the common increase in both
control and candidate is not introduced by this patch.
`rss-measure.py`, seven interleaved samples, control -> candidate least KiB:
base.js **64,788 -> 63,764**; TypeScript **88,960 -> 87,536**. Supplied-main
comparison: **63,108 -> 61,612** and **87,212 -> 84,984**. Differences are within
known host noise; no RSS win is claimed.

## Phase attribution and validation

CPU-only diagnostics, 51 warm runs, mean ms; diagnostics perturb allocation and
scheduling, so these are attribution data rather than timing gates.

| Phase | Control user / sys | Candidate user / sys |
| --- | ---: | ---: |
| Guest entry | 0.017 / 0.082 | 0.020 / 0.075 |
| Engine | 0.046 / 0.148 | 0.041 / 0.135 |
| Program native | 0.143 / 0.264 | 0.113 / 0.268 |
| Runtime native | 1.133 / 0.530 | 0.992 / 0.625 |
| Instantiate | 0.360 / 0.266 | 0.372 / 0.215 |
| Top level | 0.718 / 0.379 | 0.833 / 0.307 |
| Stores released | 0.060 / 0.057 | 0.066 / 0.046 |
| Command complete | 0.191 / 0.149 | 0.230 / 0.146 |
| Guest joined | 0.037 / 0.027 | 0.037 / 0.023 |

The supplied-main startup fault capture attributes 1.9% of faults to deep-cloned type
slices and 2.1% to module deserialization. This patch does not remove those
copies. Runtime-native faults are essentially unchanged (318.4 -> 317.4);
top-level faults differ (173.5 -> 186.2), with the cause not isolated.
Loader/file-backed memory and reservations are unchanged. Earlier smaller
reservation/guard experiments did not show a repeatable worthwhile gain.

The focused Rust regression `decoded_rec_groups_register_share_and_release_types`
passes: trusted artifact reload, recursive pairs, reference-bearing singletons,
reordered module indices, cross-module calls, and release/re-registration.
Control and candidate page stdout match exactly; disabled stderr is empty.
`tier0-packed-script-data` passes in default and unoptimized configurations
(2/2). Its binary was built through the agent wrapper, then run under the
shared unit-test lock and 8 GiB scope; unrelated helper-bin builds were stopped.
`git diff --check` and `scripts/agents.py check --path .` pass.
No checkpoint gates, full corpora, or full Test262 were run. Suggested Test262
smoke for lane-check: `built-ins/Reflect/apply`.

Next: profile remaining native metadata/signature copies with allocation counts
and complete frame pointers before choosing a larger representation change.
