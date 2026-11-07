# Embedding allocator policy and startup floor

Branch `agent/mem-retained`; trunk merged at `226dd17a`.
The branch retains `0b07942e` (owned runtime-cache reads).
## Cost model and change

Source-cold preparation allocates and frees medium multi-megabyte buffers in
successive parse, emission and linking phases. glibc's mmap/free cycle obtains
fresh zeroed pages instead of reusing the preceding phase's heap pages.
A very high mmap threshold with a large retained top chunk saves faults but
increases peak RSS. The opt-in GNU/Linux startup profile applies
`mallopt(M_MMAP_THRESHOLD, 4 MiB)`; trim threshold and top padding are unchanged.
Buffers above the threshold still use mmap. There is no new pool, retained
root, per-allocation dispatch or per-request bookkeeping.

Embedders call
`unsafe { native_allocator::configure_system_allocator_for_preparation() }`
**during single-threaded process startup, before spawning threads**. This is
not called automatically from runtime_config: glibc documents mallopt as
MT-Unsafe (`init const:mallopt`), so a library-local Once cannot make a default
runtime initialization safe with unrelated host threads allocating. Reference:
https://sourceware.org/glibc/manual/2.31/html_node/Malloc-Tunable-Parameters.html

This is a process-wide glibc policy, not a library-selected global allocator.
It affects glibc allocations made by other components. Prefixed jemalloc is
independent. Hosts using `MALLOC_MMAP_THRESHOLD_`, `MALLOC_TRIM_THRESHOLD_`, or
any `glibc.malloc.*` `GLIBC_TUNABLES` retain their settings. Programmatic policies
remain the host's responsibility. The function returns false if overridden,
unsupported or rejected. Other platforms are unchanged. The host owns whether
this measured startup profile suits its other allocation patterns.

The opt-in `probe-glibc-allocator` Cargo feature applies this profile from the
probe main before its compiler worker starts. `probe-native-allocator` instead
installs the shared executable allocator in `tier0_prepare` for comparison.
The default probe stays on System/glibc with its unmodified adaptive policy.
Lane-check must enable `probe-glibc-allocator` to measure this opt-in profile.
Allocation-accounting builds retain their diagnostic allocator.

## Floor attribution

The retained first-stdout smaps snapshots for the original `9ac4339f` comparison
are `target/bowser-floor/{probe-main,cli-main}/live.smaps`. The CLI runs tiered;
ordinary eager CLI execution has a different floor and is not comparable.
Values below are resident KiB, not peak RSS and not allocation requests:

| Mapping group | Bowser probe | Tiered CLI | Difference |
| --- | ---: | ---: | ---: |
| Host executable code | 12,076 | 7,260 | 4,816 |
| Host executable data | 4,592 | 3,080 | 1,512 |
| Native artifacts | 8,356 | 3,932 | 4,424 |
| Runtime manifest | 1,080 | 356 | 724 |
| Anonymous | 4,788 | 3,640 | 1,148 |
| Other | 2,288 | 2,436 | -148 |

The measured snapshot difference is 12,476 KiB. The historical roughly 15 MB
peak difference includes timing/layout noise and cannot be assigned wholly to
malloc. Native artifacts include Temporal (796 KiB), Intl (888 KiB), and regex
(660 KiB) in the probe, absent from the CLI print process; remaining native
artifact difference is principally runtime code/data. The probe deliberately
executes all those engines before measuring, retains public runtime Wasm bytes
and a larger manifest view, then builds another Store for the source. The CLI
uses metadata-only runtime views and its small print run loads no optional
engines. Wasmtime code/data and host text remain resident independently of
whether the native heap has freed temporary buffers.

`docs/fault-sites.md` supplies independent call-path evidence: probe print's
runtime byte copy touched 366 pages, module decoding 61, type registration 50,
function-reference initialization 55, and guest collection 84. The byte-copy
read was already improved by `0b07942e`; decoding/type costs remain.

Artifact/build state changes these mapping deltas; compare matching binaries.

## Measurements

Exploratory glibc environment sweep against the supplied main probe (CPU 18,
five runs; thresholds in bytes, trim 128 KiB) showed:

| mmap threshold | Base faults | TS faults | Base / TS least peak KiB |
| --- | ---: | ---: | ---: |
| Default adaptive | 19,088 | 26,368 | 76,740 / 101,800 |
| 256 KiB | 20,436 | 29,429 | 76,340 / 101,876 |
| 1 MiB | 19,210 | 27,281 | 76,548 / 102,392 |
| 4 MiB | 17,385 | 24,177 | 73,416 / 101,264 |
| 16 MiB | 15,313 | 21,154 | 78,348 / 106,104 |
| 64 MiB | 15,302 | 21,155 | 83,572 / 109,596 |

Final measurements held `/data/ferro-agents/tools/.measure-cpu-18.lock`, after
all own builds/tests finished. Binaries and hashes are frozen in
`target/allocator-floor/{references,binaries}.json`. RSS uses wait4, least peak
KiB and median faults. `rss-isolated-repeat.json`, nine alternating pairs:

| Workload | Default / 4 MiB peak KiB | Default / 4 MiB faults | Default / 4 MiB sys ms |
| --- | ---: | ---: | ---: |
| print | 35,796 / 35,964 | 2,094 / 2,072 | 7.1 / 6.8 |
| base | 75,884 / 71,156 | 19,093 / 17,428 | 39.8 / 39.7 |
| TypeScript | 101,020 / 99,684 | 26,215 / 24,035 | 56.7 / 51.7 |

Cold fault reductions are 8.7% / 8.3%; base RSS falls 4.6 MiB. Smaller RSS
changes and print differences are noise. The first isolated set also reduced
base faults/RSS (18,983 -> 17,367; 79,996 -> 76,400 KiB). Warm repeated
preparation trades faults for memory: base 23,707 -> 25,941 faults, peak
91,384 -> 84,752 KiB; TS 33,465 -> 34,652, peak 123,812 -> 114,988 KiB.
This is not a blanket replacement for glibc's adaptive policy.

Jemalloc's seven-pair comparison saved more faults but raised cold RSS:
base 19,147 -> 15,426 faults, 74,604 -> 86,396 KiB; TS 26,276 -> 22,640,
99,472 -> 115,188 KiB. CLI-like 512 KiB / 1 MiB oversize settings also
increased peak RSS by 14-18 MiB (`rss-jemalloc-{512k,1m}.json`).
It is not the low-RSS default this brief seeks.

`vs-quickjs.py`, seven runs each; lane 4 MiB probe / QuickJS-NG:

| Workload | Wall s F / Q | Peak MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| print preparation | .012 / .001 | 33.8 / 15.7 | 2,095 / 233 |
| base preparation | .156 / .148 | 74.8 / 34.9 | 17,389 / 8,604 |
| TS preparation | .219 / .217 | 99.9 / 66.2 | 24,004 / 16,637 |
| CLI page | .168 / .157 | 65.4 / 35.1 | 16,911 / 8,652 |

Main's corresponding base/TS faults were 19,078 / 26,284, RSS 74.9 / 99.6
MiB. Its CLI page was .170 s, 66.1 MiB, 16,959 faults. The CLI does not call
the new profile; differences there include merged trunk and measurement noise.
No wall-time improvement is established. `prepare-measure.py`, three pairs,
Bowser total instructions: main -> lane base 853.282M -> 840.877M; TS
1,297.084M -> 1,291.668M. These also include merged trunk changes.

Embedding page (seven checked runs): 22,027 -> 20,434 faults (-7.2%); sys
47.8 -> 43.8 ms; peak 89,500 -> 86,732 KiB (below the 3 MiB noise cutoff).
The lean sampler asserts QuickJS's check result. An earlier sampler with an
inflated parent-memory floor was discarded; `embedding-page.json` is corrected.

Controls: the preload check sees threshold 4,194,304, success, and no mmap for
a 2 MiB allocation; legacy mmap, legacy trim and GLIBC_TUNABLES overrides each
suppress the mallopt call. Focused idle-capacity unit: 1/1. Test262 debugger:
4/4 both normal and optimized. Agent check and diff check pass. No full gates.

## Remaining work and risk

No runtime representation or unit format changes, so no lazy identity bump is
needed. The opt-in profile trades process-wide glibc behavior for phase reuse;
long-running hosts and unrelated native allocation patterns can prefer their own
policy. It does not release the fixed code/artifact floor. Module/type decoding
remains the next memory target; it needs small/large and concurrent-engine
validation. Do not replace canonicalized engine-owned type identities with
uncanonicalized shared descriptors.

Integrator Test262 selection: `language/statements/debugger` (allocator policy
has no JS semantics-specific directory). No gate, runner, campaign/progress
ledger or external checkout was edited. Scratch is under `target/allocator-floor`.
