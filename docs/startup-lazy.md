# Startup paid for unused things

The original measurement study below is preserved as historical evidence. The
[production follow-up](#built-on-clean-main-88555121) records the approved
implementation on clean main, its switches, fresh measurements and checks.
Kernel sampling became available during that follow-up; its new attribution
supersedes the original access limitation, without filling the unresolved exit
interval with guessed cycles.

Measurement study, 13 November 2026. Base: `a67fa166c3f2ba8c4f6da47ee24e65f34245c71c`, including the expected web-builtins branch. No optimization is proposed for landing in this turn. Diagnostic source changes are preserved as patches under [startup-lazy/](startup-lazy/); profiles, binaries, private caches and large receipts remain in `target/startup-lazy/`.

The strongest fixed tax is still Wasmtime's owned module metadata. The release runtime has **1,093 module-canonical type records in 1,092 recursion groups**. Loading and releasing its metadata costs approximately **15 million user instructions** even for an empty script. Keeping the same `Module` alive across stores removes most of that work; keeping only the `Engine` alive does not. This is distinct from laziness of JavaScript constructors and function bodies, which is already working.

There are two contained page improvements: retaining the existing encoded function descriptors rather than expanding all of them, and accepting an already available, collision-resistant source identity from an embedder. A fresh CLI cannot obtain the latter saving by computing the digest somewhere else in the same invocation.

The requested kernel cycle attribution is **unavailable on this host**. Both hardware kernel events and the `cpu-clock:k` fallback were denied. The kernel tables below therefore report measured system CPU, syscall observations and fault/residency evidence, with unmeasured subdivisions identified. They do not turn syscall elapsed time into kernel cycles.

## Method, controls and limits

Read before measuring: [startup-faults](startup-faults.md), [where-time-goes](where-time-goes.md), [placed-data-mapping](placed-data-mapping.md), [lazy-linked-scripts](lazy-linked-scripts.md), [module-execution](module-execution.md), [memory-trim](memory-trim.md), the final page attribution in [direct-calls-round2](direct-calls-round2.md), and the full startup attribution in [web-builtins](web-builtins.md). Existing lazy bodies, constructor/prototype materialization, RegExp compilation, copy-on-write placed data, sorted mapped string-pool index and deferred link validation are part of the baseline.

All CLI builds used:

```sh
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
```

This is the **release CLI**, not the debug-assertion-enabled `test262` Cargo profile. No Test262 runner, merge, push or stash was used. Temporary experiments were made on local `exp/startup`; the source tree is restored for handback. The library correctness check is described at the end.

Host: Ryzen 9 7950X, 16 cores/32 logical CPUs, 64 GiB RAM, Linux/Nix, XFS. Primary timing and paired experiments pin the process to CPU 3 and leave sibling 19 idle; the RSS sampler runs on CPU 15. Runtime-size counters use CPU 2, supplementary private-field controls CPU 14. Build/test CPU sets exclude measurement cores where practical. CPU affinity applies to all child threads. Different-core or different-binary wall medians are not subtracted to claim a saving.

Each program/mode has one private cache directory (`0700`), with cold compilation discarded and a settling run before warm measurements. Six programs, both modes: empty; one-line `console.log("startup")`; the shared 2,668,373-byte page; `app-objects.0.js` (11,001 bytes); `app-vdom.0.js` (23,349); `tooling-acorn.0.js` (536,617). “Native” means ordinary `run`, against the cached shared runtime; “tiered” means `run --tiered`, default threshold 1,000. The `.0.js` programs still execute setup. Objects actually starts a tier-up worker during setup; it is not a no-JavaScript-work control.

The authoritative original-release baseline has 31 repetitions. Main paired experiments have 31 timing repetitions and 21 counter/RSS repetitions; the focused empty/page timing comparison has 101 repetitions. Clean supplied-identity, Module-retention and native reflection comparisons have 51 repetitions. Tables use paired median differences and bootstrap 95% intervals where stated. Savings are positive; negative numbers mean regressions. Intervals describe process-to-process variation, not uncertainty from an exact instruction counter.

For quiet timed blocks, the driver requires three consecutive 250 ms windows with host busy below 20% and both measurement hardware threads below 12%, then rejects the block if average host busy exceeds 22%. Accepted broad comparison windows were 7.0–17.8% busy; six blocks were rejected. The 1-minute load was 7.1–13.0 during that cohort and lagged another agent's completed tests. The focused cohort's load fell from 14.3 to 5.6 while passing the quiet CPU checks. The original baseline's load was 2.7–2.8. Later identity and cold-file receipts retain their own loads. The final native-reflection cohort had accepted host-busy windows of 13.6–21.8% and rejected 5 busy blocks. These are shared-host results, not a claim of a fully idle machine. Busy periods were used for builds, source inspection, traces and profiles.

`wait4` measures whole-process user/system time, faults and maximum RSS. The timed child is launched with `posix_spawn`, avoiding Python fork's inherited fault/RSS accounting. `taskset` is outside `perf stat`, avoiding its approximately 255,000-instruction observer cost. Timing, counters, tracing, phase counters and RSS sampling are separate passes. Per-thread phase counters are diagnostic and do not replace whole-process counts. Their syscall/clock/reporting overhead and uncovered main/thread work leave a residual. Peak `RssAnon` and `RssFile` are independent `/proc/PID/status` sample maxima, lower bounds; they need not occur together. File RSS is not unique physical memory and must not be added to the page cache as if independent.

`perf stat -e instructions:u,instructions:k,cycles:u,cycles:k` was attempted. User events work; kernel events are unsupported/permission-blocked (`perf_event_paranoid=2`, no privileged override). `perf record -e cycles:k -g`, `cpu-clock:k`, and `perf trace -s` were also denied. `strace -c -f` (seven repeats) and full `-ff -T -yy` traces provide the nearest available syscall evidence. No host-wide security settings or page caches were changed. [capabilities.json](startup-lazy/capabilities.json) preserves the unsupported/permission-denied outputs.

## Warm process baseline

Wall is median ms; user/system are **means** in ms because short-run CPU accounting splits fluctuate substantially. Instructions/cycles are user-mode millions. Minor faults are whole-process `wait4` medians, including faults incurred inside `read`; warm major-fault medians are zero. Peak anonymous/file RSS is KiB, from a separate sampled pass. Kernel instructions/cycles are N/A for every row.

| Program / mode | wall | user | system | ins:u M | cycles:u M | minor | major | Anon KiB | File KiB |
|---|---|---|---|---|---|---|---|---|---|
| empty-tiered | 5.477 | 2.234 | 3.268 | 25.24 | 12.91 | 1235 | 0 | 3656 | 17980 |
| empty-native | 5.240 | 2.633 | 2.713 | 25.15 | 12.76 | 1221 | 0 | 3648 | 14568 |
| log-tiered | 5.444 | 2.608 | 2.953 | 25.29 | 13.13 | 1230 | 0 | 3680 | 17004 |
| log-native | 5.193 | 2.391 | 2.946 | 25.15 | 12.53 | 1221 | 0 | 3644 | 15432 |
| page-tiered | 21.836 | 11.603 | 10.628 | 135.92 | 61.09 | 4906 | 0 | 17640 | 24572 |
| page-native | 25.131 | 14.027 | 11.578 | 130.23 | 72.57 | 5716 | 0 | 20260 | 34028 |
| objects-tiered | 7.326 | 3.982 | 3.449 | 39.75 | 18.61 | 1519 | 0 | 4620 | 18176 |
| objects-native | 6.060 | 2.878 | 3.236 | 30.46 | 14.79 | 1366 | 0 | 4112 | 15592 |
| vdom-tiered | 5.925 | 2.399 | 3.503 | 26.12 | 13.53 | 1293 | 0 | 3800 | 16784 |
| vdom-native | 5.782 | 2.930 | 2.807 | 27.05 | 13.78 | 1304 | 0 | 3896 | 15392 |
| acorn-tiered | 8.840 | 4.356 | 4.767 | 44.13 | 21.97 | 2183 | 0 | 7172 | 18036 |
| acorn-native | 8.852 | 4.517 | 4.633 | 53.62 | 23.51 | 2065 | 0 | 6728 | 18172 |

The previous 14–15 ms system-time result is not reproduced by this quiet release CLI: the tiered page is about **10.6 ms system / 11.6 ms user**, still almost half of CPU time. Empty startup pays about 3.3 ms system time. The difference is a configuration/host/cohort observation; this study cannot assign the earlier discrepancy to one change.

## Kernel time: what is measured and what remains unknown

An additional 51-run diagnostic records process `getrusage` at entry to `main` and immediately before returning from `main`, then subtracts those readings from `wait4`. The last interval includes remaining Rust/C exit code and kernel address-space teardown; it is **not a pure `exit_mmap` sample**. Means below are system ms, with disjoint intervals. The independently measured baseline above is authoritative for absolute performance.

| Program / mode | before main | inside main | after main | total | minor faults before / inside / after |
|---|---|---|---|---|---|
| empty-tiered | 1.116 | 1.558 | 0.389 | 3.062 | 465.6 / 775.9 / 1.3 |
| empty-native | 1.008 | 1.571 | 0.405 | 2.984 | 465.5 / 758.4 / 1.4 |
| log-tiered | 1.078 | 1.322 | 0.365 | 2.764 | 465.6 / 747.7 / 1.0 |
| log-native | 0.945 | 1.403 | 0.373 | 2.720 | 465.4 / 742.5 / 1.1 |
| page-tiered | 1.013 | 7.976 | 1.371 | 10.360 | 465.7 / 4426.6 / 1.0 |
| page-native | 0.920 | 9.316 | 1.135 | 11.370 | 465.5 / 5112.7 / 1.0 |
| objects-tiered | 1.035 | 2.162 | 0.520 | 3.716 | 465.3 / 1054.8 / 1.1 |
| objects-native | 0.986 | 1.488 | 0.368 | 2.842 | 465.4 / 860.5 / 1.0 |
| vdom-tiered | 1.088 | 1.443 | 0.382 | 2.914 | 465.4 / 788.0 / 1.1 |
| vdom-native | 1.053 | 1.716 | 0.408 | 3.177 | 465.2 / 800.7 / 1.0 |
| acorn-tiered | 1.170 | 2.762 | 0.744 | 4.677 | 465.5 / 1677.4 / 1.0 |
| acorn-native | 0.982 | 2.808 | 0.576 | 4.367 | 465.4 / 1602.0 / 1.2 |

For the tiered page this brackets about **1.01 ms before main, 7.98 ms inside main, and 1.37 ms after the last main marker** (10.36 ms total in this diagnostic cohort). Corresponding minor faults average 466, 4,427 and 1. The tail is a substantial cost with essentially no new page faults. `_exit` cannot remove the kernel's final destruction of the address space.

| Cause | Kernel cycles | Measured evidence / scale | What could remove or move it | Embedders |
|---|---|---|---|---|
| Process/ELF startup, loader relocations, initial allocator setup | unavailable | Before-main system means: empty 1.12 ms, page 1.01 ms; ~466 minor faults. Main-image relocations leave ~1,232 KiB anonymous dirty pages (308 pages) in smaps. | Reuse a process; reduce relocations/image inputs. Prefaulting does not eliminate relocation writes. | CLI per process; browser once; worker depends on snapshot/process boundary. |
| Source/cache reads and anonymous destination pages | unavailable; no isolated kernel CPU split | Page source 2.67 MB; lazy header about 1.58 MB; current-thread identity/cache/restore phase 1,349 minor faults, of which descriptor decode has 455. A `read` can fault its destination in kernel mode, absent from `minor-faults:u`. | Fewer representations/copies; map appropriate immutable records; reuse verified source/metadata. Read-buffer prefault experiment below has no resolved win. | All, per newly loaded script; module reuse alone does not remove these. |
| Runtime/unit file mappings and code publishing | unavailable | Page full trace maps runtime image 12,468,448 B, then protects the image read-only and its 8,351,744 B text RX. Runtime linear-data image aliases another 348,160 B. Page also loads shell, entry, RegExp and Intl images. | Retain the same Module/mapping across stores; optional-module partitioning; touch less. Whole-image population regresses. | Browser/worker reuse; CLI needs a different persistent image mechanism. |
| Wasm/GC reservations, protection and demand-zero faults | unavailable; not all inside one syscall | Six 4,362,076,160 B `PROT_NONE|MAP_NORESERVE` reservations in the page trace (~24.4 GiB virtual). Only selected ranges are made writable. Initial GC capacity 16 MiB; after page execution ~3,973,120 B resident, 3,972,528 B allocated, zero collections. | Smaller appropriate reservations affect virtual bookkeeping; fewer touched pages affect resident cost. Populate only likely-used nursery ranges, or defer heap components. Reuse Store/heap only with correct realm isolation/reset. | Per Store/page/worker; fixed mappings shared only when their ownership permits. |
| Placed script data, file faults and CoW | unavailable | Data length 4,640,432 B: 4,636,672 B fixed-mapped plus 3,760 B copied tail. Post-execution smaps: mapped 4,528 KiB, resident 3,312 KiB, **928 KiB anonymous CoW** (232 pages). | Existing mapping already avoids bulk copy. Fewer writes/relocations could reduce CoW; read population mostly advances faults. | All new stores; clean backing can share, mutated pages cannot. |
| Threads/stacks and allocator purge traffic | unavailable | Two `clone3` calls in empty/log/page/vdom/acorn: allocator background thread and guest thread. Objects tiered has three. Guest stack reservation ~16 MiB; allocator thread ~8 MiB; mostly unresident. | Start purger on first sustained need; checked use of caller's adequate stack. Tier workers/Rayon are already demand-started on ordinary warm paths. | CLI short jobs most; browser/worker purge behavior differs. |
| Explicit store/Module unmaps, allocator releases | unavailable | Page median 16 `munmap`; full trace includes six Wasm reservations, GC-side allocation, runtime image, shell and guard stacks. Median strace `munmap` elapsed ~0.225 ms tiered / 0.938 ms native page, not kernel CPU. | Module reuse; avoid explicit destruction only at final process exit. Store drops in a live process must still release resources. | CLI final exit; retaining immutable Modules helps others. |
| Process exit/address-space teardown | unavailable | After-main system means 0.389 ms empty, 1.371 ms tiered page, 1.135 ms native page; page tail range 1.119–1.844 ms. Includes C/Rust exit remainder. | Reuse a process / worker snapshot process. `_exit` only skips user cleanup and explicit unmaps; final kernel teardown remains. | CLI; browser once; worker if process exits. |

These rows intentionally do **not** claim an additive kernel stack partition. Before-main / inside-main / after-main is the available additive CPU partition; the middle causes overlap. Root-access kernel stack profiling is the next measurement needed before claiming that mapping, allocator or faults account for a particular percentage of kernel cycles.

The syscall count table covers every program/mode. `read` includes loader/cache inputs; `futex` includes the main thread waiting for the guest. Strace elapsed syscall time is perturbed and can include waiting; it must not be summed into system CPU.

| Program / mode | mmap | mprotect | munmap | madvise | read | clone3 | futex |
|---|---|---|---|---|---|---|---|
| empty-tiered | 41 | 19 | 16 | 5 | 26 | 2 | 6 |
| empty-native | 39 | 15 | 15 | 5 | 22 | 2 | 4 |
| log-tiered | 41 | 19 | 16 | 5 | 27 | 2 | 4 |
| log-native | 39 | 15 | 15 | 5 | 23 | 2 | 6 |
| page-tiered | 48 | 38 | 16 | 5 | 32 | 2 | 6 |
| page-native | 45 | 33 | 15 | 5 | 25 | 2 | 6 |
| objects-tiered | 46 | 25 | 19 | 7 | 33 | 3 | 10 |
| objects-native | 39 | 17 | 15 | 5 | 23 | 2 | 6 |
| vdom-tiered | 41 | 21 | 16 | 5 | 30 | 2 | 6 |
| vdom-native | 40 | 16 | 15 | 5 | 23 | 2 | 6 |
| acorn-tiered | 46 | 38 | 16 | 5 | 30 | 2 | 6 |
| acorn-native | 43 | 32 | 15 | 5 | 23 | 2 | 6 |

For the page, median strace elapsed times are: `read` 1.495 ms, `mmap` 0.083, `mprotect` 0.103, `munmap` 0.225, `madvise` 0.015, `clone3` 0.036, `futex` **10.294**. The last number is mainly a wait, not ten milliseconds of kernel execution. The full page trace's five `madvise` calls are allocator feature probes (`DONTNEED`, `FREE`), two stack guard installs, and released guest stack pages (`DONTNEED`). It does not show a large eager Wasmtime population sweep. Wasmtime's code publication, linear-memory growth/guards and memory images primarily account for its `mmap`/`mprotect` traffic here.

User page-fault-address profiles were attempted with fixed period one and joined to `MMAP2` regions. The host's 3,000 samples/s ceiling **throttled them severely**: e.g. an empty trace captured a median 597 events versus ~1,235 total faults. [faults.json](startup-lazy/faults.json) explicitly labels these as incomplete samples/lower bounds. They identify anonymous allocator/loader and file artifact regions but cannot support exact per-region fault shares or a count of all CoW breaks. Smaps' 928 KiB CoW and 3.97 MB GC residency are better evidence for those regions; source/header page counts inferred from bytes are estimates, not kernel fault attribution.

### Deliberately cold file data

Nine alternating cold/warm pairs use private copies of source/cache files, `fdatasync` + `posix_fadvise(DONTNEED)` for eviction, read-all for priming, and `mincore` before each run. Every cold copy had **0 resident file pages**, every warm copy all pages resident. The CLI and shared libraries remain warm; this is neither a cold machine nor a cold compilation measurement. No shared benchmark/cache files were evicted. Cold-file results are exploratory (load ~4.1–4.7), not mixed into the quiet warm ranking.

| Program / mode | evicted MiB | warm wall ms | cold wall ms | warm / cold major faults | warm / cold minor faults |
|---|---|---|---|---|---|
| empty-tiered | 15.1 | 6.447 | 18.476 | 0 / 58 | 1239 / 1217 |
| empty-native | 15.2 | 6.381 | 17.262 | 0 / 56 | 1221 / 1197 |
| page-tiered | 25.7 | 24.417 | 53.168 | 0 / 140 | 4900 / 4867 |
| page-native | 166.7 | 28.064 | 81.075 | 0 / 265 | 5698 / 5580 |

Evicted cache bytes include unused artifacts, so “bytes evicted” is not bytes read. Native page cache files total ~167 MiB while only a subset faults. The increased major faults and wall time show why a warm-file startup saving should not be advertised as an equivalent cold-storage saving.

## User-side phases and causes

The next table extends the earlier warm-page phase table. Values are millions of user instructions, nine diagnostic repetitions. `exec` **includes** bootstrap and link; those two columns are nested details, not extra costs. `guest` subtracts those nested spans in tiered mode and includes deferred bytecode placement. Native entry wraps its bootstrap inside `exec`, so there is no separately measured native bootstrap/link split. `other` is whole-process baseline minus disjoint diagnostic spans, an approximate residual across cohorts, not an instrumented phase.

| Program / mode | engine | identity/cache | runtime | instantiate | bootstrap* | link* | exec inclusive | guest | release | other≈ |
|---|---|---|---|---|---|---|---|---|---|---|
| empty-tiered | 0.10 | 0.50 | 12.48 | 3.18 | 3.82 | 0.06 | 3.90 | 0.02 | 3.39 | 1.68 |
| empty-native | 0.10 | 0.33 | 12.51 | 3.18 | — | — | 3.83 | incl. bootstrap | 3.40 | 1.80 |
| log-tiered | 0.10 | 0.50 | 12.48 | 3.18 | 3.82 | 0.09 | 3.94 | 0.02 | 3.40 | 1.68 |
| log-native | 0.10 | 0.35 | 12.50 | 3.18 | — | — | 3.83 | incl. bootstrap | 3.40 | 1.79 |
| page-tiered | 0.10 | 20.18 | 12.46 | 3.16 | 3.82 | 11.81 | 91.82 | 76.18 | 5.31 | 2.89 |
| page-native | 0.10 | 26.92 | 11.76 | 18.28 | — | — | 52.43 | incl. bootstrap | 7.64 | 13.09 |
| objects-tiered | 0.10 | 0.60 | 12.47 | 3.17 | 3.82 | 0.13 | 17.55 | 13.60 | 3.47 | 2.39 |
| objects-native | 0.10 | 1.16 | 12.03 | 3.62 | — | — | 8.28 | incl. bootstrap | 3.44 | 1.85 |
| vdom-tiered | 0.10 | 0.70 | 12.46 | 3.17 | 3.82 | 0.19 | 4.23 | 0.22 | 3.42 | 2.05 |
| vdom-native | 0.10 | 1.59 | 11.93 | 3.90 | — | — | 3.93 | incl. bootstrap | 3.47 | 2.14 |
| acorn-tiered | 0.10 | 2.36 | 12.44 | 3.18 | 3.82 | 1.56 | 20.70 | 15.32 | 3.43 | 1.93 |
| acorn-native | 0.10 | 6.45 | 11.97 | 4.32 | — | — | 17.87 | incl. bootstrap | 3.46 | 9.45 |

The tiered page reproduces the earlier execution result: **76.18 M** guest instructions including deferred bytecode placement, **20.18 M** source identity/cache/record restoration, **11.81 M** script link, **12.46 M** runtime native load, **5.31 M** store plus module release, **3.82 M** bootstrap, **3.16 M** instantiation, **0.10 M** actual Engine setup. Native's larger residual includes CLI/source preparation outside the instrumented host phases; the native reflection experiment below identifies about 10.1 M of the page residual as eager short-identity hashing. Neither the diagnostic table nor a few symbol samples should be forced to close that gap exactly.

| Phase / symbols (release) | Why the work happens | Needed now? | Deferrable part and ownership |
|---|---|---|---|
| Main/engine setup: loader, allocator, `Engine::new`, runtime config | Process state, stack/trap machinery, compilation policy; source read happens before some host spans. | Required to execute any program, at least once per process/Engine. | Reuse Engine/process. No evidence Engine construction itself is a major instruction target (~0.1 M). |
| Identity/cache: `sha2::sha256::x86::digest_blocks`, `jawsm::function_source::script_identity`, `script_sources::register_unhashed`, cache path/stat/read, `LazyScriptUnit::restore_parts` | Strong source+configuration cache identity, source reflection and stable script identity, restoration of validated records. | Strong identity needed for any cached program. Source reflection/expanded per-function records are paid even when never requested. | Accept caller's existing strong digest, avoid duplicate conversions; encoded descriptor fallback below. SHA-256 remains the default. |
| Native load: `postcard::from_bytes`, `TypeRegistryInner::{register_module_types,register_new_rec_group}`, hash/equality of `WasmSubType`, `StringPool::use_artifact`, code publish | Deserializes every function/global/export/type record and registers the runtime's type graph. | Only a subset of these built-ins/types is exercised, but today's typed code requires canonical IDs before use. | Shared Module lifetime, offset-based metadata archive, optional module partitioning, or dependency-aware lazy registration. |
| Instantiation: `Instance::{get_func_ref,initialize_and_return_funcref}`, `CompiledFunctionsTable::func_loc`, VMctx/global/table setup | Per-Store globals/heap/VM state, imports and requested function refs. | Some essential; sizes depend on all declared globals/functions/tables, not only executed bodies. | Correct per-function barriers and less declared state. Wasmtime table lazy-init and lazy VMFuncRefs are **already enabled**; do not count enabling them again as a new optimization. |
| Bootstrap: `install_globals`, `fs_property_transition_flags`, `fs_apply_property_descriptor`, `propertymap_set`, `offset_to_string` | Intrinsic root identities and global property installation, small preludes, event-loop helpers. | Some roots required even by empty; most public names never read. | Static pending-global table can defer values/descriptors with reflection semantics; cannot skip all bootstrap (empty traps in tier0 record creation). |
| Script link: name interning, `Program::bind`, `dynamic::insert`, data/descriptor registration | Stable name IDs, descriptor/free-variable binding, script units and bytecode directory setup. | Many descriptor/name records belong to functions never called; global declaration semantics still apply immediately. | Keep descriptors encoded; bind functions/relocations on demand with stable indices and a general fallback. |
| Guest: `fs_tier0_loop`, recipe loop, feedback window, `Data::plan`, property/dictionary operations; native script functions; lazy RegExp/Intl module entry | The script's actual top-level/setup work, plus first-use engine modules/bodies. | Needed by these programs. The page genuinely loads RegExp and Intl; they must not be classified as unused startup work. | Some representational overhead can improve; simply deferring real setup changes program semantics. |
| Release: `TypeCollection::drop`, registry group removal/hash-map removal, Vec/map/Arc destruction, Store release and unmaps | Owned metadata and per-Store roots are released. | Required for long-lived-process Store isolation/resource release. Process-final metadata destruction is redundant work before the OS reclaims memory. | Exit-only policy, or share immutable Module state until Engine shutdown. Host resource cleanup and observable output must finish. |

Fixed-period instruction and cycle profiles were collected for all twelve cases, with the perf map and without it (ELF symbols), with `--user-callchains --call-graph dwarf,8192`. Early periods were too aggressive and throttled; the later 16,000,019-instruction / 5,000,003-cycle profiles have no lost or throttled records. They are sparse (empty instruction profiles only 31 samples across 31 processes) and can alias deterministic startup positions. Thus **exact phase counters and paired elisions size work; samples corroborate symbols rather than supply precise percentages**. Perf-map recording itself adds symbol formatting, function-name lookup and allocator work: it is an observer, not the baseline. [symbols-elf.json](startup-lazy/symbols-elf.json) and [symbols-map.json](startup-lazy/symbols-map.json) retain top leaves for every case. In particular, acorn-native's `classify_object_over_fdes` stack is `__register_frame_info_bases → UnwindRegistration::new`, not JavaScript parsing. Profile dumps stay in `target/`.

An additional timestamp-aligned phase/symbol pass uses `--clockid mono`, period 8,000,009 instructions and 2,000,003 cycles (15 visits per case, mapped and ELF). Entire throttled runs were excluded. Native page cycle sampling at 2 M was heavily throttled, so it is replaced with 31 clean visits at period 5,000,003. Every retained program/event set has at least 11 unthrottled visits; no lost records. Per-program leaf summaries are `startup-lazy/phase-{elf,map}-PROGRAM-MODE.json`; [profile-limits.json](startup-lazy/profile-limits.json) records exact periods/exclusions. These runs include the diagnostic counters/phase reporter and still cannot estimate precise phase percentages. Only the named guest thread is assigned to guest spans; other threads are outside. The perf-map observer adds roughly 40 M instructions inside the page runtime-load span alone, so it must not be priced as ordinary startup.

In the aligned page ELF pass, cycle leaves corroborate SHA-256 in identity/cache, Vec expansion in descriptor decode, `WasmSubType` deserialization in metadata, registry/hash-consing in registration, `CompiledFunctionsTable::func_loc` in instantiation, property transitions in bootstrap, `link_script_unit_with_lazy` in name linking, `Data::plan` in data registration, tier0 loops in execution and registry removal in release. Small phases often have no instruction samples. Their exact diagnostic span counters, not an invented zero cost, remain the size evidence.

### Runtime metadata, once per what?

The release runtime's 1,093 types are **972 function types, 97 structs, 22 arrays and 2 other/exception types**. There are 5,032 Wasm functions including imports, 1,530 Wasm globals, 6,368 exports, 156,782 encoded metadata bytes, 8,351,744 native-text bytes, and a 12,468,448-byte image. These are not counts of JavaScript global properties. Native page script units add their own large metadata: 736 types/groups, 22,010 Wasm functions, 10,277 globals, 451,444 encoded metadata bytes and 45,948,928 native-text bytes, even though most function bodies never execute during setup.

These are module-canonical records to visit/register, not a claim that every load allocates 1,093 fresh Engine slots: the shell/entry and retained live Modules can already share canonical groups. The number of distinct newly inserted engine IDs was not separately counted. The registry is **per Engine**; `TypeCollection` registration is **per loaded Module**, not per Store. Live Modules in the same Engine share hash-consed groups. Deserializing another copy still walks/decodes the module and constructs its maps. Dropping the last group owner releases it; retaining an Engine alone does not pin all runtime groups. Stores instantiated from one retained Module do not repeat its registration. The warm standalone path loads a fresh Module from disk each process, and the diagnostic same-Engine/no-Module-cache loop also reloads it for each store. A browser already retaining its runtime Module has already earned that reuse benefit.

For each recursion group, registration canonicalizes references against previously registered dependencies, forms/hashes an interning key (with a borrowed singleton fast path where possible), looks up or inserts the group, assigns engine-local shared type IDs, retains outgoing group edges, records type/group ownership and supertype ancestry, installs function trampoline-type relationships and GC layouts for GC types, then constructs module/engine index and trace/trampoline maps. Module imports/globals/function uses are canonicalized too. GC layouts are not the explanation for all 1,093 types: most are signatures. Release decrements ownership, removes now-unreachable groups/layouts/trampoline/supertype entries and destroys owned metadata containers. The Engine registry lock and engine-local IDs constrain any lazy/snapshot design.

Matched release subphase counts (single diagnostic shape runs, hence small run-to-run counter noise):

| Runtime-only subphase | release M instructions |
|---|---|
| metadata decode | 4.03 |
| mapped locations and names | 0.77 |
| register module types | 6.11 |
| trace and trampoline maps | 0.11 |
| canonicalize runtime usage | 0.27 |
| unregister type collection | 1.48 |
| module metadata and type release | 3.31 |

Unregister is nested inside module release; do not add it twice.

These replace, rather than repeat, the earlier debug-assertion numbers. Registration is ~6.11 M rather than 9.0 M; decode ~4.03 M rather than 5.2 M; release ~3.31 M rather than 4.0 M. Names/locations are ~0.77 M after the sorted string index already included in this branch, not the old 2.8 M. Do not attribute the entire historical name-index saving to another proposed change here.

The following approaches have different scope:

* **Reuse `Module` within an Engine:** measured below, available now as an ownership choice. Cache by Engine identity plus complete artifact identity; preserve configuration/ISA/build/GC settings. Bound retained bytes and entries and invalidate when owners/configuration change. The diagnostic uses a 16-entry cache but is not a production byte-bounded cache.
* **Registry/image snapshot:** not implemented or timed. A snapshot must be keyed by collision-resistant runtime-image identity plus engine/build/ISA/GC configuration and restore/rebase IDs and dependencies consistently. Raw `VMSharedTypeIndex` values are not portable between arbitrary Engines. Best-case avoidable work is the measured registration/maps plus decode/release, not the whole startup time. Long-lived Module reuse demonstrates the prize; it is not proof of the same saving in a fresh-process snapshot.
* **Lazy registration by recursion group:** not implemented or timed. Register dependency closure before any cast, allocation, subtype test, indirect/ref call, trampoline or GC tracing operation can observe a type. Imported types and code/VMctx references need stable handles or checked resolution. An unused class can share signatures with used code; a group is not necessarily an independent built-in. Direct pointers/code assumptions and concurrent first use require a correct general path.
* **Read metadata in place:** not implemented or timed. Current postcard decoding creates owned variable-size maps, vectors, signatures and strings; arbitrary borrowed deserialization is insufficient. An offset-based validated archive with mapped-owner lifetime, bounds/alignment checks and old-format fallback could remove decode allocations and much destruction. It would still need registration. Decode+metadata release counts are a bound, not a measured wall saving for this redesign.
* **Skip process-final destruction:** measured separately. This is valid only after required guest/host completion and output/cache handling. It is not appropriate when dropping a Store inside a live browser or worker host.

## Direct slope against unused runtime size

Padding is inserted in the DSL after normal compiler passes. Functions are uncalled `i32 → i32` leaves with an already existing signature; globals are initialized mutable `i32`; types are unique two-field GC structs with one dependency on the preceding type. The text-only control has one function in all three variants with increasing unrolled integer operations. It changes code bytes without changing types, function count, globals or encoded module/type metadata (`.wasmtime.info`) size. The 48 KiB text increase also adds 17,028 bytes of mapped address-map records and one trap byte; these are included in full image growth. Each compiler-affecting variant has a separate private cache; first run is discarded.

The table records whole-process instruction deltas, not just the loader. No JavaScript code uses any padding. Native text and full image sizes are exact file-layout measurements. Fifteen counter repetitions; fault/residency passes use 31. Exported-function/global slopes intentionally include export records; private-field controls disentangle that. Functions/globals/types/text are not independent in an ordinary feature patch, so their slopes must not be added twice.

| Padding variant | empty M ins | page M ins | empty minor | page minor | image B | native text B | metadata B |
|---|---|---|---|---|---|---|---|
| size-base | 25.24 | 136.11 | 1242 | 4910 | 12468448 | 8351744 | 156782 |
| fn256 | 25.51 | 136.38 | 1248 | 4920 | 12608736 | 8404992 | 162414 |
| fn1024 | 26.32 | 137.18 | 1263 | 4932 | 13025504 | 8556544 | 179310 |
| global256 | 25.37 | 136.22 | 1251 | 4865 | 12481696 | 8351744 | 159790 |
| global1024 | 25.76 | 136.58 | 1271 | 4936 | 12521632 | 8351744 | 169006 |
| web-none | 24.69 | 135.56 | 1217 | 4886 | 12208104 | 8216576 | 153025 |
| web-four | 25.18 | 135.99 | 1241 | 4902 | 12442008 | 8335360 | 156365 |
| text0 | 25.25 | 136.12 | 1227 | 4858 | 12468672 | 8351744 | 156804 |
| text1024 | 25.25 | 136.12 | 1245 | 4912 | 12485056 | 8364032 | 156804 |
| text4096 | 25.25 | 136.12 | 1246 | 4913 | 12534208 | 8400896 | 156804 |
| type-base | 25.28 | 135.83 | 1247 | 4909 | 12468448 | 8351744 | 156782 |
| type128 | 26.24 | 136.78 | 1264 | 4925 | 12472568 | 8351744 | 159849 |
| type512 | 29.09 | 139.59 | 1332 | 4983 | 12484936 | 8351744 | 169065 |
| v7-base | 25.26 | — | 1145 | — | 12468448 | 8351744 | 156782 |
| private-fn256 | 25.40 | — | 1144 | — | 12521952 | 8359936 | 160622 |
| private-fn1024 | 25.79 | — | 1148 | — | 12678368 | 8384512 | 172142 |
| private-global256 | 25.32 | — | 1160 | — | 12470176 | 8351744 | 158510 |
| private-global1024 | 25.49 | — | 1175 | — | 12475552 | 8351744 | 163886 |

Derived observed slopes (0 to 1,024 entries, or 0 to 512 types):

| per added… | empty tiered ins | page tiered ins | empty native ins | page native ins | image B | text B |
|---|---|---|---|---|---|---|
| exported function | 1051.0 | 1038.9 | 1051.2 | 1095.1 | 544.0 | 200.0 |
| private function | 518.1 | — | — | — | 205.0 | 32.0 |
| exported i32 global | 504.5 | 459.4 | 504.1 | 539.4 | 51.9 | 0.0 |
| private i32 global | 227.0 | — | — | — | 6.9 | 0.0 |
| canonical GC type | 7444.9 | 7339.7 | 7441.5 | 9818.0 | 32.2 | 0.0 |
| KiB unused text | 3.6 | -140.0 | 60.3 | 5.5 | 1365.3 | 1024.0 |

An exported dummy function costs about **1,051 instructions**, versus **518** private. It adds about **544 image bytes / 200 native-text bytes**, versus **205 / 32** private: the exported version includes an approximately 168-byte array-to-Wasm host trampoline. A mutable exported `i32` global costs about **504 instructions**, versus **227** private, with ~52 versus ~7 image bytes and no native text. These are representation-specific slopes; a GC reference global, signature with many references or imported function need not have the same cost.

The unique GC-type chain adds approximately **7,445 instructions/type** to empty tiered startup, of which the diagnostic registry slope is ~4,026/type, metadata release ~2,276/type (including ~1,423 unregister), decode ~907/type, plus maps/instantiation/other work. Native page's total type slope is higher (~9,818/type); shared-type/import/canonicalization paths and heap/allocation state differ. It is a measured workload difference, not a universal type constant. The release web-group marginal registry cost is ~6,100 instructions/type and release ~2,500/type. Additional metadata decoding ranges roughly **18–38 instructions/encoded byte** across these shapes, rather than a universal 35. Allocation shape, signature contents and ownership matter.

The first four web groups in this **release** off/on comparison add 118 functions, 30 globals, 39 types/groups and 116 KiB text; the clone group adds another 14 functions, 1 global, 6 types/groups and 16 KiB text. This differs slightly from the older debug-profile 119/31/41 and 120 KiB accounting; the actual release image counts above govern this study. The first four add about **0.430 M page instructions (0.317%)**; all five about **0.552 M (0.407%)**. Their public descriptors cost very little relative to metadata. Exact counts, bytes and loader subphase deltas are in [slopes.json](startup-lazy/slopes.json).

Adding **48 KiB of unused native text** with fixed metadata changes empty instructions by only +173 and page by −6,730 in this cohort: **no resolved positive instruction slope**. This is not evidence that text has zero kernel/cold-I/O cost. Fault-around, layout, ASLR and file residency make the small fault/RSS differences noisy. For exported padding, empty minor faults rise roughly 21 for 1,024 functions and 29 for 1,024 globals; these correspond to about 0.02/0.03 faults per entry in this layout, not universal per-entry fault constants. Text-only fault medians move more than the tiny expected incremental touched text, so no precise faults/KiB claim is justified. “Bytes mapped per entry” uses full artifact growth (rounded by mmap at the page boundary); it is not resident bytes per entry.

The resident-memory check does not support an allocation-count-to-RSS conversion. Separate empty-tiered sampled peaks give these changes versus each same-binary control (KiB); file deltas are particularly sensitive to fault-around/layout and are not attributed solely to new text:

| Added padding | Total minor faults | Peak Anon Δ KiB | Peak File Δ KiB |
|---|---:|---:|---:|
| 1,024 exported functions | +21 | +48 | +388 |
| 1,024 private functions | +3 | +104 | +1,016 |
| 1,024 exported globals | +29 | +68 | −500 |
| 1,024 private globals | +30 | +156 | −336 |
| 512 canonical GC types | +85 | +320 | −112 |
| 48 KiB unused native text | +19 | +8 | −1,492 |

For the type chain, +320 KiB anonymous peak is about 640 resident bytes/type in this allocation state, far above its ~32 image bytes/type. This is a measured aggregate layout/allocator outcome, not a `size_of` for an isolated registry node. The negative file RSS deltas elsewhere demonstrate why these samples cannot establish exact physical memory saved per metadata entry.

### Global object and unused script functions

The empty realm has **81 own global properties**, five enumerable: `atob`, `btoa`, `structuredClone`, `print`, `queueMicrotask`. [global-properties.json](startup-lazy/global-properties.json) records the exact baseline order, kinds and attributes without reading property values. Some public properties are already accessors for lazy built-ins. Private Wasm globals (1,530) and their VMctx state must not be confused with these 81 descriptors.

The census runs after bootstrap, then instruments named global read/bare-identifier and global-scope slot paths. It changes generated code and is never used for timing. It observes initial-name probes of **0 empty, 1 log, 29 page, 7 objects, 6 vdom, 10 acorn**. The page shadows `EventTarget`, `TextDecoder` and `TextEncoder`, so those names are not evidence that the original values were materialized. Computed/explicit global-object accesses are not comprehensively counted: these are observed name probes, not an exact count of distinct original intrinsic values used. Details: [census.json](startup-lazy/census.json).

Whole tiered bootstrap is 3.824 M instructions and ~163 current-thread minor faults for every program: that is an **upper bound** for any global-installation-only saving. It includes required roots, prototype identities and preludes, so dividing 3.824 M by 81 is not a valid cost per descriptor. Emptying only the five web installers before passes saves **13,423 whole-process instructions** (81 → 72 own globals; nine public names omitted), with no resolved wall win (sequential empty control 4.269 ms vs 4.334 ms; not a paired ranking measurement). That changes the available globals and is only an empty-program diagnostic bound. An initial late elision saved only ~2,000 instructions because earlier passes had already inlined work; it is superseded. Skipping all bootstrap traps even for empty (`fs_tier0_script_record` cast failure), and is not a valid “saved time” experiment.

A correct pending-global table must preserve original own-key order even if values are touched out of order; `Object.keys(globalThis)` and `Reflect.ownKeys` must see pending names without forcing their values. `in`, `hasOwn`, prototype lookup and descriptors must agree. Data descriptors must remain data descriptors; an observable substitute getter is incorrect. Preserve writable/configurable/enumerable flags, nonconfigurable `undefined`/`NaN`/`Infinity`, deletes/tombstones, delete-and-readd insertion position, `defineProperty`/overwrites, global var/lexical rules, intrinsic aliases and identity, and per-realm roots when public properties are replaced or deleted. Existing lazy accessor properties must retain their actual descriptor behavior. This is not implemented here and has no measured full-version saving; do it after the larger measured paths.

The page restores **15,518 function descriptors / 23,260 free records**, links 517,292 bytes of name text and retains 4,003,381 bytes of descriptor/source representation. Its warm deferred-body file contains **151 entries / 64,757 bytes**, consistent with the vast majority remaining unmaterialized; entries are a cache/materialization count, not an exact call-coverage count. Linking still costs 11.81 M: names 3.65 M / 136 faults; bind 1.85 M / 5 faults; data+registration 6.25 M / 194 faults; imports 0.018 M; instantiation/tables 0.025 M. These are average phases, not all safe-to-remove work. Top-level hoisting, closures and reachable function objects must retain their immediate observable semantics.

A direct controlled script-size check puts 0/1,024/4,096 never-called functions inside a never-called `outer`, avoiding a global declaration per padded function. It still restores their descriptors. Fifteen whole-process counter and nine phase repetitions, tiered only:

| uncalled functions | source B | total M ins | descriptor decode M | link M | names M | data+registration M | link minor |
|---|---|---|---|---|---|---|---|
| 0 | 29 | 25.28 | 0.00 | 0.06 | 0.01 | 0.00 | 11 |
| 1024 | 31687 | 26.77 | 0.40 | 0.41 | 0.21 | 0.16 | 38 |
| 4096 | 129991 | 30.51 | 1.48 | 1.32 | 0.71 | 0.56 | 98 |

From 0 to 4,096, link costs **306 instructions per uncalled function**, of which ~170 are name work and ~136 data/registration; restore descriptor decode adds ~361/function. Total startup slope is ~1,279/function including source identity, records, execution/setup and release. Bind is flat (~572 instructions) here because these functions have no free variables; the page's closures have additional work. Bodies remain deferred. This supplies a direct unused-script-function slope rather than dividing page totals by its function count.

The descriptor experiment invokes the **existing validated encoded-table decoder** on restore (canonical large tables, >512 functions), retaining the existing general fallback. It removes eager expansion of arrays and per-function vectors, rather than removing functions or trusting unchecked bytes. Existing `BodyContexts` are already an `Arc<BTreeMap>`; this study found no deep per-Program contexts clone to eliminate. Measured layouts are Program 200 B, Tables 64 B, Function 40 B, Free tuple 12 B. Retaining encoded bytes still copies the input descriptor slice into its owned Vec; bind still allocates free-variable results and names/bytecode directories. The report does not infer an RSS reduction from fewer allocations.

### Identity and hashing

SHA-256 binds executable cache artifacts to exact source and configuration, preventing accidental/adversarial cache collisions. It stays. The short UTF-16/FNV script-source identity serves reflection/source cataloguing and is **not** a collision-resistant executable-cache key; byte/source verification and the strong identity family remain necessary. The measured supplied-entry diagnostic receives the exact same already-verified 256-bit identity and uses the **same cache keys and inodes** as its control. A real API must scope it to the exact source/configuration input, not a global environment variable that accidentally covers nested eval/dynamic source.

This removes ~6.86 M user instructions on the tiered page and ~6.84 M native; acorn saves ~1.38 M. It does not remove source reads or all UTF-16/reflection work. If a browser/network/content store or worker loader already possesses a collision-resistant digest bound to these exact bytes, passing it is useful; otherwise the CLI must still hash. The earlier `provided-sha` prototype used a different lazy key family and different artifact inodes, and gave a spurious empty wall regression despite near-zero instruction change. Its timings are preserved but **superseded for ranking** by `provided-entry`.

## Experiments and measured opportunities

All primary elisions leave the script's observed output/status equal to control (144 checks; BENCH setup/init clock fields excluded). They are diagnostics, not sufficient API designs. Wall effects are not additive: e.g. retaining metadata and skipping all teardown overlap, and first-use costs may simply move into a later request. Per-program results with user/system deltas, cycles, faults and peak anonymous/file RSS are in [experiments-tiered.json](startup-lazy/experiments-tiered.json), [experiments-native.json](startup-lazy/experiments-native.json), [entry-identity.json](startup-lazy/entry-identity.json) and [focus-summary.json](startup-lazy/focus-summary.json).

| Program / mode | no teardown | encoded descriptors | no allocator bg | caller thread | populate GC 4MiB | populate all code |
|---|---|---|---|---|---|---|
| empty-tiered | 0.347 | 0.001 | -0.031 | 0.074 | -1.140 | -0.161 |
| empty-native | 0.366 | 0.018 | 0.063 | 0.102 | -1.176 | -0.156 |
| log-tiered | 0.329 | 0.118 | 0.144 | 0.081 | -1.110 | -0.096 |
| log-native | 0.303 | -0.059 | 0.066 | 0.133 | -1.106 | -0.116 |
| page-tiered | 0.501 | 0.238 | 0.061 | 0.061 | 0.184 | -0.226 |
| page-native | 0.679 | -0.068 | 0.207 | -0.120 | 0.167 | -8.204 |
| objects-tiered | 0.407 | 0.121 | 0.340 | 0.283 | -0.683 | -0.722 |
| objects-native | 0.432 | 0.061 | -0.019 | -0.053 | -1.121 | -0.916 |
| vdom-tiered | 0.355 | -0.014 | 0.075 | 0.097 | -1.191 | -0.821 |
| vdom-native | 0.467 | 0.028 | 0.201 | 0.278 | -1.155 | -0.894 |
| acorn-tiered | 0.424 | 0.083 | 0.067 | 0.069 | -1.108 | -0.948 |
| acorn-native | 0.509 | 0.014 | 0.139 | 0.108 | -1.075 | -1.155 |

Wall ms saved; focused 101-run empty/page tiered values replace broad timing values where available. Other rows are broad 31-run results and may be unresolved. See JSON intervals. Native encoded-descriptor values are negative controls (path unused).

| Clean supplied entry identity | wall saved ms | 95% interval | user ins saved M | user CPU saved mean ms | system CPU saved mean ms |
|---|---|---|---|---|---|
| empty-tiered | 0.073 | [-0.032, 0.184] | 0.00 | 0.076 | -0.013 |
| empty-native | -0.109 | [-0.191, 0.007] | -0.00 | 0.007 | -0.039 |
| log-tiered | 0.032 | [-0.100, 0.133] | 0.00 | 0.060 | -0.022 |
| log-native | 0.015 | [-0.083, 0.067] | -0.00 | -0.530 | 0.533 |
| page-tiered | 0.904 | [0.842, 1.078] | 6.86 | 1.289 | -0.366 |
| page-native | 1.054 | [0.856, 1.120] | 6.84 | 0.632 | 0.276 |
| objects-tiered | -0.035 | [-0.064, 0.114] | -0.43 | -0.205 | 0.188 |
| objects-native | -0.017 | [-0.154, 0.119] | 0.03 | -0.066 | 0.072 |
| vdom-tiered | -0.058 | [-0.139, 0.080] | 0.07 | -0.345 | 0.332 |
| vdom-native | -0.057 | [-0.095, 0.088] | 0.06 | -0.005 | -0.025 |
| acorn-tiered | 0.134 | [0.064, 0.271] | 1.38 | 0.243 | -0.117 |
| acorn-native | 0.212 | [0.130, 0.381] | 1.37 | 0.191 | 0.065 |

CPU split means are noisy; e.g. an opposite-signed user/system pair is not proof of moving work across privilege levels. No kernel PMU count was available. Objects-tiered background tier-up makes its instruction deltas less stable.

| Focused candidate | ins:u saved M | cycles:u saved M | user saved mean ms | system saved mean ms | minor saved | peak Anon saved KiB | peak File saved KiB |
|---|---|---|---|---|---|---|---|
| empty-tiered/no-teardown | 3.59 | 1.45 | 0.103 | 0.234 | 16 | -8 | 724 |
| empty-tiered/encoded | -0.00 | 0.14 | -0.232 | 0.189 | 0 | 4 | -28 |
| empty-tiered/no-bg | 0.01 | 0.15 | -0.159 | 0.126 | 4 | 0 | 40 |
| empty-tiered/main-thread | 0.20 | -0.05 | -0.194 | 0.253 | 17 | 48 | -36 |
| empty-tiered/populate-gc4 | -0.00 | -0.20 | 0.035 | -1.185 | -903 | -3636 | 64 |
| page-tiered/no-teardown | 5.50 | 0.18 | -0.027 | 0.396 | 14 | 0 | 176 |
| page-tiered/encoded | 6.76 | 1.83 | -0.065 | 0.385 | 7 | 8 | -72 |
| page-tiered/no-bg | -0.04 | -0.15 | -0.466 | 0.521 | -223 | 2392 | -208 |
| page-tiered/main-thread | 0.21 | -0.51 | -0.198 | 0.276 | 15 | 60 | -16 |
| page-tiered/populate-gc4 | 0.03 | 0.70 | -0.580 | 0.675 | -55 | -224 | 100 |

The following five have the largest relevant measured page effects among reuse/deferral policies. This ranking mixes explicitly labelled embedder boundaries; **Module reuse is not a fresh-process snapshot measurement**. The fifth is a conditional fault-batching experiment and fails badly on empty, so it is not a blanket recommendation.

| Rank / policy | tiered page ms saved | empty tiered ms saved | page / empty user ins saved M | Where it applies |
|---|---|---|---|---|
| 1. Retain Module across stores | 1.344 (incremental, noisy) | 1.165 | 14.78 / 14.81 | Engine/Module reused; not fresh CLI |
| 2. Caller supplies existing strong identity | 0.904 [0.842, 1.078] | 0.073 [−0.032, 0.184] | 6.86 / ~0 | Caller already owns verified digest |
| 3. Exit after required completion | 0.501 [0.327, 0.579] | 0.347 [0.281, 0.421] | 5.51 / 3.59 | Process-final CLI only |
| 4. Keep descriptors encoded | 0.238 [0.130, 0.457] | 0.001 [−0.110, 0.081] | 6.76 / ~0 | New large tiered script/store |
| 5. Selective nursery fault batching | 0.184 [0.074, 0.394] | −1.140 [−1.206, −1.056] | 0.035 / ~0 | Only known high-use heap; reject blanket policy |

1. **Retain immutable Modules for the Engine lifetime or a bounded cache.** The N=8 minus N=1 experiment keeps the Engine in both arms and subtracts first-process construction/destruction differences. Per extra store: tiered empty 14.81 M instructions and 1.165 ms saved; page 14.78 M and 1.344 ms. Native page saves 36.22 M and 4.794 ms because its script Module is also reused. The tiered page wall series is noisy (individual incremental savings −0.75 to +2.41 ms); it is not comparable in confidence to the 101-run focused pair. Immutable code and metadata can share; mutable globals/heaps/realm state cannot. Browser hosts that already keep one Module get no additional gain. Worker hosts can amortize it only if their restored objects really retain compatible engine/module state. Fresh CLI needs a snapshot/archive design; no equivalent CLI wall saving is claimed.
2. **Accept a pre-existing strong entry identity.** Clean 51-run pair: page tiered 0.904 ms [0.842, 1.078], native 1.054 [0.856, 1.120]. Empty tiered 0.073 [−0.032, 0.184], i.e. no resolved empty benefit. SHA-256 work is avoided only when the caller already did it for another purpose. Build a typed/source-scoped API with default hashing and configuration binding, not a weaker key or unchecked fast path.
3. **Finish the CLI, then skip process-final redundant destruction.** Focused 101-run pair saves page 0.501 ms [0.327, 0.579], empty 0.347 [0.281, 0.421]; 5.51 M / 3.59 M user instructions. The diagnostic exits after guest settlement/error checks, before Store/Module drops. A production path must flush output, complete required cache writes and host cleanup, propagate errors/status, and distinguish externally owned resources. It cannot be applied to browser page/store drops. It does not avoid kernel final process teardown or reduce peak RSS.
4. **Keep cold per-function descriptors encoded, then extend first-use linking carefully.** Focused page saving 0.238 ms [0.130, 0.457], empty 0.001 [−0.110, 0.081]; 6.76 M page instructions. No material measured peak anonymous RSS saving (median ~8 KiB). Correctness needs validated byte ranges, stable function/free-variable IDs, source ownership, closure bindings, mutable global aliases, `toString`, old cache fallback and concurrent first-use registration. The tested path already has most representation machinery; complete first-call linking is not implemented or measured. Applies per new script/store in all embedders.
5. **Batch population of a demonstrably used nursery range, or touch less instead.** Full 4 MiB population saves page 0.184 ms [0.074, 0.394] but **costs empty 1.140 ms [1.056, 1.206]**, adds ~3,636 KiB anonymous RSS and ~903 total minor faults there. Page anonymous RSS rises ~224 KiB and total minor faults ~53, even while user-mode fault exceptions drop. Population faults occur inside `madvise`; physical memory work did not vanish. This is a selective policy experiment, not a semantic deferral win. A checked workload/heap-growth trigger and first-use implementation are needed; blanket prefaulting is rejected.

A narrower process-exit experiment retains loaded Modules until OS exit, while still dropping Stores and running normal CLI completion. This is not a disk registry snapshot and does not avoid initial registration. A 51-run quiet pair isolates much of metadata destruction without bypassing Store cleanup:

| Retain Modules only | wall saved ms | 95% interval | user ins saved M |
|---|---|---|---|
| empty-tiered | 0.226 | [0.112, 0.357] | 3.45 |
| empty-native | 0.311 | [0.190, 0.443] | 3.56 |
| log-tiered | 0.287 | [0.187, 0.351] | 3.45 |
| log-native | 0.317 | [0.230, 0.473] | 3.55 |
| page-tiered | 0.392 | [0.230, 0.507] | 3.42 |
| page-native | 0.555 | [0.396, 0.773] | 7.76 |
| objects-tiered | 0.208 | [0.122, 0.301] | 3.62 |
| objects-native | 0.279 | [0.122, 0.330] | 3.59 |
| vdom-tiered | 0.297 | [0.117, 0.423] | 3.46 |
| vdom-native | 0.329 | [0.208, 0.467] | 3.61 |
| acorn-tiered | 0.238 | [0.143, 0.450] | 3.40 |
| acorn-native | 0.187 | [0.099, 0.436] | 3.50 |

On the tiered page it saves **0.392 ms [0.230, 0.507] and 3.42 M instructions**; empty **0.226 ms [0.112, 0.357] and 3.45 M**. Native page saves 0.555 ms / 7.76 M. These are alternatives overlapping the full-exit and reuse experiments, not additional savings. The prototype deliberately leaks retained immutable Modules for final process exit; that is inappropriate per live-process Store drop. It preserves host Store destruction, but would still need a documented process-final ownership policy.

Other candidates and failed controls:

* **Threads on first need:** allocator background-thread suppression saves no resolved wall time (page +0.061 ms [−0.081, 0.132], empty −0.031 [−0.139, 0.079]); page anonymous peak falls ~2.39 MiB, but total minor faults rise ~223 and instructions do not improve. Keep purging for long-lived burst/idle hosts; the existing CLI default's one-second dirty decay and one background thread are a retention tradeoff, not simply waste. Starting it only after sustained use is reasonable, not justified here as a timed win. Use `_RJEM_MALLOC_CONF=background_thread:false` to prevent creation before main; stopping it from main can already have paid creation.
* **Run guest on caller's thread:** with both arms given a 16 MiB stack limit, page saving +0.061 ms [−0.091, 0.178], empty +0.074 [−0.035, 0.143]; ~0.21/0.20 M instructions and ~17 fewer faults. No resolved wall benefit. The CLI spawns the guest for a known adequate stack; removing it requires a checked stack contract and fallback, not an unchecked main-thread shortcut. Existing tier-up pools are already lazy on the empty/page path. No eager Rayon pool is observed in warm traces.
* **Whole-code-image `MADV_POPULATE_READ`:** tiered page −0.226 ms in the broad cohort (interval crosses zero); native page **−8.204 ms** [−8.94, −7.57]. It eagerly faults large unused script text and defeats demand paging. Do not build this. READ population of placed data and WRITE population of read buffers have no resolved win. A 512 KiB GC population has no resolved page effect in the broad 31-run cohort. These results favor less touching over indiscriminate bulk faulting.
* **Lazy entire global object:** no implementation/timed full-version result. 3.824 M bootstrap instructions is a strict inclusive bound, and the web installer elision is tiny. Correct reflection/deletion/global-binding semantics make it more work than the contained descriptor change. Counts of unused globals alone do not rank it above module metadata.
* **Native per-function linking/metadata:** Wasmtime already delays VMFuncRef initialization and table entries, but native page still carries 22,010 function and 10,277 global records and a ~46 MB text section. A richer manifest/first-call scheme or optional runtime modules might avoid metadata and protection/teardown work; no safe complete prototype was measured. Native first-start compile cost is outside the warm study.

### Deferring native source-reflection identity: a measured rejection for the page

One additional warm-cache diagnostic bypasses the CLI's eager `register_owned` before a native cache hit. The cached loader already calls `register_unhashed`, so the short reflection identity is computed on first source lookup instead. **SHA-256 cache identity and the same native artifact keys remain unchanged.** This tests when the work is needed, not a weaker executable-cache key. Tiered uses another entry path and is unaffected.

Fifty-one quiet paired visits per native program:

| Program / mode | Wall ms saved [95% interval] | User M instructions saved | Peak Anon KiB saved | Total minor faults saved |
|---|---:|---:|---:|---:|
| empty-native | -0.063 [-0.173, 0.082] | -0.003 | -4 | 3 |
| log-native | 0.001 [-0.112, 0.130] | -0.004 | 4 | 4 |
| page-native | -1.524 [-1.789, -1.256] | -0.124 | -2616 | -654 |
| objects-native | 0.000 [-0.064, 0.041] | 0.029 | -20 | -3 |
| vdom-native | -0.012 [-0.124, 0.131] | 0.331 | -48 | -6 |
| acorn-native | 0.283 [0.183, 0.410] | 7.491 | -524 | -129 |

The native page **regresses 1.524 ms**. It needs source reflection during startup: nine diagnostic phase pairs move about **10.09 M instructions into guest execution** (52.435 → 62.526 M), while whole-process instructions do not fall. Acorn's guest execution remains 17.868 M and **7.49 M whole-process instructions disappear**, saving 0.283 ms [0.183, 0.410]. This explains most of native's previously uncovered CLI/source phase residual, and distinguishes needed work from unused work. The page's original residual contains roughly 10 M eager reflection-identity instructions, not another 10 M of unclassified Wasmtime metadata.

The diagnostic also makes an extra pending-source copy rather than transferring its owned input. On page it adds **2,616 KiB peak anonymous RSS and 653 total minor faults**, with **1.106 ms more mean system CPU**; acorn adds ~524 KiB / 130 faults. The syscall/fault/copy effects are coupled, so these are not an isolated universal cost per fault. This is direct evidence that moving hashing and adding a representation can erase an apparent startup benefit. A proper version needs ownership-preserving pending registration, transient lifetime/cap accounting, full source/reflection identity and fallback on a cache miss. Reusing a cached reflection identity authenticated by the existing strong source key is another unmeasured option; no weak cache key is proposed. The Unicode `toString`/identity/stack oracle and all six output/status comparisons pass. Results: [source-reflection.json](startup-lazy/source-reflection.json), [reflection-phases.json](startup-lazy/reflection-phases.json). Do not ship this copying bypass for the page.

## Recommendation and verification

**Build the encoded-descriptor restore path first**, with the existing validated large-table specialization and general fallback. It is contained, benefits the default tiered page, removes a repeatable 6.76 M instructions, and has a positive focused wall interval without needing a new persistent runtime format. Do not advertise an RSS reduction. Offer a source-scoped precomputed strong-identity API next when an embedder already holds the digest; it has the larger measured page wall saving but no free benefit for a normal hashing CLI.

For the larger architectural work, ensure browser/worker hosts retain Modules before designing a registry snapshot. The measured 14.8 M fixed per-store instruction saving and the private/export/type slopes justify investigating a validated mapped metadata archive and image-keyed canonical registry restoration for process-per-program hosts. First obtain privileged kernel stack evidence and separate snapshot restore costs; do not assume a user-instruction improvement removes the ~1 ms loader or ~1.4 ms exit kernel intervals. Lazy recursion-group registration and a virtual global object are later, higher-risk designs with no measured complete implementation here.

Correctness checks: all 144 primary diagnostic workload/mode/variant outputs and exit codes, plus 60 clean-identity/Module-retention/source-reflection control and variant checks, match after excluding only benchmark clock fields; a separate 600-function descriptor oracle checks captures, live/reassigned globals, Unicode source, descriptors, reflection and two sequential stores with reused Engine/Modules. It prints the same success twice. The selected library-test invocation through `scripts/agent-cargo.sh test --lib ...` was broadened by the wrapper's pre-`--` filtering behavior and ran the library suite: **518 passed, 24 ignored, 0 failed**. It was not a Test262 runner/campaign. No tests/gates/adapter or protected ledgers were edited. No shipping runtime change remains in the source tree.

Remaining costs reviewed: encoded restore still owns/copies descriptor bytes, and names/free-binding/data registration remain eager; source and record reads still allocate/copy; mapped placed data still incurs CoW; Module caching retains real metadata/code and needs byte bounds; process exit remains kernel work. Lower allocation traffic is not evidence of lower resident memory. All instruction savings are user counts, not invented kernel counts.

Not completed: privileged kernel stack/cycle partition; a production registry snapshot, read-in-place archive, dependency-lazy type registration or fully virtual global object; full per-function native linking; worker snapshot restoration and concurrent multi-store memory/load tests. These are explicitly unmeasured rather than ranked by guessed milliseconds. No five-hour production implementation is implied by the diagnostics.

Reproduction entry points and small data are in [startup-lazy/README.md](startup-lazy/README.md). No individual saved study file exceeds 100 KiB. Profiles stay in `target/`. Final branch/head and `agents.py check` receipt are recorded there.

## Built on clean main (88555121)

The implementation branch starts at `origin/main` 88555121; only this study was
copied from 7d880a17. `src/web_builtin_sources.json` is absent. The earlier
measurement patch is historical evidence, not a patch applied to this branch.

### Part 1: encoded cached descriptors

`LazyScriptUnit` restore now uses the existing validated retained-buffer decoder
for large legacy tables (>512 functions and outside coalescing eligibility).
`FERROSCRIPT_ENCODED_DESCRIPTORS=0` selects the former eager decoder; default is
on. Eligibility is checked before allocating: small/flagged records get the
original decoder without an intermediate descriptor copy. The specialization
checks all spans, script/free/batch bounds and actual retained capacity, then
keeps scalar records encoded until accessed. Its general fallback remains.

There is no wire-format, link-record, body-record or identity change: re-encoding
a restored unit produces identical metadata, and the original native digest is
preserved. Old valid records are read identically; malformed records still fail
validation before linking. The header is still read into owned memory; the
encoded descriptor slice is copied once into an exact-size Vec, while header
storage is temporary. Sources, contexts, bound free-variable records and names
retain their existing ownership. Placed data remains mapped copy-on-write.

A Node-checked large-table regression covers captured values, live/reassigned
globals, Unicode function names/source, reflection and Error.stack. A linked
restore test runs it in two sequential Stores with the same Engine and Modules,
finishes tier-up at threshold two and checks that the cold table remains encoded.
The test exposed and fixes a source-registry accounting bug: lazy stack line
indexes are now published and charged under the release/eviction lock. Without
that charge, releasing a transient Unicode script could underflow the registry's
byte total. Existing malformed/legacy/identity descriptor tests pass (5 tests),
as does the new linked replay test. Final full checks and measurements follow.

### Part 3: process-final CLI cleanup

The CLI now retains its private run Stores at a non-returning command boundary,
which also keeps their instantiated Modules/Engine alive. Library entry points
never enable this policy by reading the environment. `run` alone opts in;
`FERROSCRIPT_RUN_FAST_EXIT=0` selects complete teardown. Errors still return
through command handling before status selection. Completed guest turns settle
tier work on error as well as success, worker queues receive ordinary shutdown,
and explicit tier0-body cache publication remains outside Store cleanup and
finishes before exit. Output is flushed; `std::process::exit` preserves C atexit
hooks and allocator statistics. This is not `_exit` inside guest execution.

A focused CLI test passes in native and tiered modes for normal/microtask output,
uncaught error, unhandled rejection, fuel exhaustion and the absence of Node's
`process` API; control and fast exit have equal status/stdout/stderr. It also
checks that first-call body caches are published and replayed with fast exit.
The existing bounded settle policy is preserved, including its permitted
abandonment of compiles beyond the deadline. Final measurements and signal/
allocator/perf-map checks are recorded below.

### Part 2: typed, source-checked supplied identities

The API accepts `SourceIdentity::new(SourceDigestAlgorithm::Sha256, [u8;32])`.
`LazyScriptSnapshot::cache_key_material_with_source_identity` supports hosts that
already retain their Engine/runtime Modules; the reference-host convenience API
is `run_lazy_program_with_source_identity`. The default/no-digest path is
unchanged. The A/B switch is `FERROSCRIPT_SOURCE_IDENTITY=0`.

A supplied digest selects a private atomic hint; it never directly selects
executable code. The hint contains the complete exact source and its original
engine-computed SHA-256/configuration identity. Every byte is compared on a hit,
then the existing strong-key artifacts are used. A wrong same-length digest that
selects other source misses. Algorithm/value and configuration are bound into the
hint key and the new snapshot key domain; ordinary executable/body key families
and formats remain unchanged. A cold hint miss computes the original SHA-256.

This intentionally retains an O(n) byte comparison rather than probabilistic
sampling. It adds a mapped read and exact source copy on disk under the existing
512 MiB LRU budget, but no second owned source buffer on a warm hit. The mapping
is dropped before loading the script record. Details and cache-owner threat
boundary are documented in [host-contract.md](host-contract.md). The pure
validation test covers same-length wrong source, configuration/value mismatches
and every truncated prefix; an execution test checks repeated A/B source changes
under one deliberately incorrect digest. Measurements follow below.

### Production measurements and interpretation

All three controls are available without rebuilding. Defaults enable encoded
restore and CLI process-final exit; a supplied identity is opt-in at the API.
Only `0` disables each optimization. The CLI controls use the same saved release
binary, source, and private 0700 cache per program/mode. Two preparation runs are
discarded. All visits below are warm-cache **tiered** startup with no workload
iterations. Acorn, Babel and Terser are the corresponding `tooling-*.0.js` files
in `/data/ferro-agents/shared-bench/wl`.

There are **71 paired repetitions per arm per pass**: separate wall/rusage,
`instructions:u,instructions:k,cycles:u,cycles:k`/fault counters, and sampled
RssAnon/RssFile peaks. CPU 3 is pinned; its sibling 19 is checked idle, and the
sampler runs on CPU 15. Before timing, three 250 ms checks require host busy
<20% and both sibling CPUs <12%; a timed block is rejected at host busy >=22%.
The CLI cohort accepted 71 blocks, rejected four, and had **6.8–19.6% host busy**,
load-average-one-minute **6.17–11.12** (load includes preceding builds/tests).
The API cohort accepted 71, rejected three, busy **6.0–21.1%**, load **3.43–4.15**.
Untimed work continued while the host was busy. All measured major-fault counts
are zero. Bootstrap intervals describe this cohort, not every host or embedder.

Exact candidate/control medians, means, paired intervals, kernel counters and
file-backed peaks are in [built-results.json](startup-lazy/built-results.json),
[built-identity-switch.json](startup-lazy/built-identity-switch.json) and the
ordinary-no-digest controls in [built-identity.json](startup-lazy/built-identity.json).
The reductions preserve both marginal medians and paired differences.

Baseline: both CLI switches disabled. CPU columns are mean user/system time; wall and counters are medians. RSS is the median of sampled per-process peaks, a lower bound.

| Tiered program | Descriptors | Wall ms | User / system ms | Instructions U / K, M | Minor faults | Peak Anon / File, KiB |
| --- | --- | --- | --- | --- | --- | --- |
| empty | 0 | 4.910 | 2.442 / 2.422 | 25.228 / 9.241 | 1203 | 3664 / 20764 |
| page | 15518 | 21.500 | 11.703 / 9.463 | 136.024 / 28.645 | 4852 | 17632 / 29224 |
| acorn | 372 | 8.365 | 4.550 / 3.665 | 44.113 / 14.165 | 2136 | 7148 / 22128 |
| babel | 1197 | 9.645 | 5.086 / 4.449 | 54.709 / 15.025 | 2353 | 8004 / 23712 |
| terser | 1937 | 10.744 | 5.406 / 5.163 | 60.514 / 16.730 | 2689 | 9376 / 22968 |

Part 1, encoded restore with full teardown. Arrows are marginal medians; savings are paired control-minus-candidate medians with bootstrap 95% intervals. They need not equal subtraction of the marginal medians.

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.910 → 4.998 | -0.034 [-0.171, 0.021] | 25.228 → 25.229 | 1203 → 1204 | 3664 → 3656 |
| page | 21.500 → 21.172 | 0.346 [0.193, 0.496] | 136.024 → 129.236 | 4852 → 4845 | 17632 → 17604 |
| acorn | 8.365 → 8.408 | -0.067 [-0.194, 0.016] | 44.113 → 44.114 | 2136 → 2137 | 7148 → 7148 |
| babel | 9.645 → 9.584 | 0.059 [-0.057, 0.117] | 54.709 → 54.220 | 2353 → 2367 | 8004 → 8068 |
| terser | 10.744 → 10.706 | -0.027 [-0.122, 0.107] | 60.514 → 59.613 | 2689 → 2676 | 9376 → 9312 |

Part 3, process-final CLI exit, with eager descriptors in both arms.

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.910 → 4.701 | 0.222 [0.154, 0.270] | 25.228 → 21.643 | 1203 → 1195 | 3664 → 3668 |
| page | 21.500 → 21.136 | 0.436 [0.261, 0.523] | 136.024 → 130.544 | 4852 → 4841 | 17632 → 17620 |

Both CLI defaults together (encoded descriptors and process-final exit).

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.910 → 4.658 | 0.262 [0.185, 0.377] | 25.228 → 21.644 | 1203 → 1195 | 3664 → 3652 |
| page | 21.500 → 20.544 | 0.738 [0.604, 0.914] | 136.024 → 125.601 | 4852 → 4837 | 17632 → 17604 |

Part 2 uses the library example, with supplied identity in both arms: hint reuse disabled → enabled. Both arms fully release their Stores. These absolute times are not CLI controls.

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 5.025 → 5.075 | -0.039 [-0.105, 0.213] | 24.761 → 24.757 | 1042 → 1044 | 2992 → 2976 |
| page | 22.832 → 22.058 | 0.731 [0.592, 0.858] | 135.136 → 128.629 | 5892 → 5910 | 22052 → 22052 |

Hardware counter savings, kept separate from wall time. U/K are user/kernel instructions. Negative values mean extra work. These own-process PMU counts do not close the unresolved final-exit interval.

| Experiment | Empty Δ instructions U / K, M | Page Δ instructions U / K, M | Page Δ kernel cycles, M |
| --- | --- | --- | --- |
| Encoded | -0.001 / -0.046 | 6.788 / 0.011 | 0.080 |
| CLI exit | 3.585 / 0.490 | 5.482 / 2.907 | 3.089 |
| Both CLI defaults | 3.585 / 0.505 | 10.421 / 2.946 | 3.366 |
| Supplied identity, same API | 0.005 / -0.031 | 6.509 / -0.278 | -0.301 |

The page's encoded restore saving is repeatable in user instructions and wall
time. Empty and Acorn never enter the large-table specialization: their switch
is not even read on restore. Their small instruction differences and unresolved
wall intervals are controls, not gains. Babel saves 0.490 M instructions and
Terser 0.901 M, but neither wall interval resolves a saving here. Babel's sampled
peak rises by about 64 KiB despite fewer instructions; allocator/page placement
matters. No general RSS improvement is claimed. Encoded records retain one exact
byte-buffer copy and the batch index; they do not turn the entire link header,
name vectors, sources or Wasmtime metadata into mapped views.

CLI exit saves 0.222 ms on empty and 0.436 ms on page. On page, the combined
10.421 M user-instruction saving is less than 6.788 + 5.482 M because encoded
restore already avoids destruction of expanded descriptors. The combined paired
wall saving is **0.738 ms [0.604, 0.914]** on page and **0.262 ms [0.185, 0.377]**
on empty. Retaining a Store does not remove the kernel's obligation to reclaim
its address space. Small sampled RSS changes at this scale are not a memory
benefit of leaking until exit.

The identity example uses the library defaults (8 MiB heap rather than CLI's
16 MiB, library allocator/placed-data defaults), retains full teardown in both
arms, and reads a 32-byte binary digest file prepared outside the timed child.
A real embedder already holding those bytes avoids that extra file read. It
keeps encoded descriptors enabled in both arms. The primary same-API A/B saving
is **0.731 ms [0.592, 0.858]**, **6.509 M user instructions**, with **17 additional
paired total minor faults** and no resolved Anon change. It adds 0.278 M measured
kernel instructions: byte comparison/mapping still costs work. Against the
ordinary no-digest API, the page saves 0.811 ms [0.689, 0.936] and 6.491 M user
instructions. The disabled typed-API arm itself differs by 0.184 ms from that
ordinary control without an instruction reduction; this unexplained wall shift
is why the same-API switch comparison is the headline, rather than treating all
of that difference as removed hashing. Empty has no resolved wall benefit.

The warm identity hit maps and compares the entire source, then drops that
mapping before unit loading. It does not hash it again. A cold/mismatched hint
still hashes and publishes an additional exact source copy on disk (page:
about 2.6 MB plus 113 bytes), under the existing 512 MiB logical unit-cache LRU
and build retirement. This consumes disk and shared file-cache memory even if
sampled process peaks do not rise. There is no second owned source copy on a
warm hit. Source input ownership, reflection registration and unit-header/name
copies otherwise remain as before. The no-identity API performs its original
SHA-256 path and does not inspect the identity switch or create hints.

Applicability is by ownership boundary:

| Change | CLI process per program | Browser retaining runtime Module | Worker/snapshot host |
| --- | --- | --- | --- |
| Encoded descriptors | Each cached lazy unit restore | Each restored script unit; a reused restored unit pays once, not once per Store | Same for cached-unit restore; no gain if snapshot already retains the prepared representation |
| Supplied exact-byte SHA-256 | No automatic benefit: CLI does not already hold the digest | Saves a source-key calculation when the digest is already available over the compiled UTF-8 bytes | Same; no gain if a snapshot already retains the final source/cache identity |
| Process-final exit | Enabled only at `run`'s non-returning boundary | Never enabled by ordinary library/Store use | Never enabled by ordinary library/Store use |
| Retain runtime Module | Would need a long-lived process | Already done by both real embedders; no new work | Already done; no new work |

### Native `run` follow-up

The same binary was measured for all five programs in native mode with separate
0700 caches, two discarded preparation runs, and 71 repetitions in each pass.
The native cohort accepted 71 quiet blocks and rejected five: host busy
**3.5–21.4%**, load-average-one-minute **3.13–12.19**. All major faults are zero.
[Built-native.json](startup-lazy/built-native.json) preserves every control and
candidate measurement. The native cached execution path does not restore the
tiered lazy descriptor table, so Part 1 is a negative control here: all five
user-instruction effects are below 0.003 M, and all wall intervals cross zero.
CLI exit does apply, saving **0.274 ms [0.220, 0.346]** / **3.690 M user
instructions** on empty, and **0.522 ms [0.345, 0.619]** / **7.868 M** on page.
The combined native CLI defaults have the same instruction saving; their wall
estimates overlap exit-only and do not establish an encoded-descriptor effect.
The supplied-identity convenience API experiment above is tiered; its native
fallback still hashes as before. Embedders using `LazyScriptSnapshot` can use the
typed key-material API for either policy.

Baseline: both CLI switches disabled. CPU columns are mean user/system time; wall and counters are medians. RSS is the median of sampled per-process peaks, a lower bound.

| Program | Restore specialization | Wall ms | User / system ms | Instructions U / K, M | Minor faults | Peak Anon / File, KiB |
| --- | --- | --- | --- | --- | --- | --- |
| empty | not used | 4.909 | 2.462 / 2.434 | 25.122 / 9.265 | 1181 | 3632 / 18812 |
| page | not used | 25.849 | 14.121 / 11.448 | 130.099 / 37.093 | 5678 | 20244 / 37960 |
| acorn | not used | 8.727 | 4.533 / 4.201 | 53.590 / 15.565 | 2060 | 6704 / 18732 |
| babel | not used | 9.225 | 4.745 / 4.460 | 44.525 / 16.344 | 2184 | 7160 / 19628 |
| terser | not used | 10.696 | 5.984 / 4.647 | 75.280 / 15.541 | 2336 | 7876 / 25844 |

Part 1, encoded restore with full teardown. Arrows are marginal medians; savings are paired control-minus-candidate medians with bootstrap 95% intervals. They need not equal subtraction of the marginal medians.

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.909 → 4.968 | -0.029 [-0.118, 0.033] | 25.122 → 25.122 | 1181 → 1181 | 3632 → 3636 |
| page | 25.849 → 26.052 | -0.113 [-0.271, 0.089] | 130.099 → 130.099 | 5678 → 5679 | 20244 → 20240 |
| acorn | 8.727 → 8.939 | -0.109 [-0.256, 0.033] | 53.590 → 53.590 | 2060 → 2060 | 6704 → 6712 |
| babel | 9.225 → 9.329 | -0.015 [-0.195, 0.097] | 44.525 → 44.526 | 2184 → 2183 | 7160 → 7160 |
| terser | 10.696 → 10.815 | -0.105 [-0.223, 0.051] | 75.280 → 75.281 | 2336 → 2335 | 7876 → 7884 |

Part 3, process-final CLI exit, with eager descriptors in both arms.

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.909 → 4.643 | 0.274 [0.220, 0.346] | 25.122 → 21.433 | 1181 → 1171 | 3632 → 3640 |
| page | 25.849 → 25.406 | 0.522 [0.345, 0.619] | 130.099 → 122.231 | 5678 → 5672 | 20244 → 20244 |

Both CLI defaults together (encoded descriptors and process-final exit).

| Program | Wall before → after, ms | Paired wall saved, ms [95%] | User instructions before → after, M | Minor faults before → after | Peak Anon before → after, KiB |
| --- | --- | --- | --- | --- | --- |
| empty | 4.909 → 4.620 | 0.341 [0.257, 0.397] | 25.122 → 21.434 | 1181 → 1170 | 3632 → 3624 |
| page | 25.849 → 25.249 | 0.616 [0.479, 0.727] | 130.099 → 122.231 | 5678 → 5671 | 20244 → 20248 |

Hardware counter savings, kept separate from wall time. U/K are user/kernel instructions. Negative values mean extra work. These own-process PMU counts do not close the unresolved final-exit interval.

| Experiment | Empty Δ instructions U / K, M | Page Δ instructions U / K, M | Page Δ kernel cycles, M |
| --- | --- | --- | --- |
| Encoded | -0.001 / -0.003 | 0.002 / -0.030 | 0.098 |
| CLI exit | 3.690 / 0.578 | 7.868 / 6.546 | 7.219 |
| Both CLI defaults | 3.688 / 0.581 | 7.869 / 6.546 | 7.226 |

### Kernel attribution with symbols available

During this follow-up `perf_event_paranoid=1` allowed own-process kernel PMUs;
`kptr_restrict` became 0 and kallsyms addresses resolved. No sysctl was changed
by this work. `perf trace -s` still cannot read raw syscall tracepoints, so
seven `strace -c -f` visits are used. CPU-wide `perf stat -a -C 3 -e cycles:k`
is denied. Profiles and large logs remain under `target/startup-build/`.

This profile uses the saved **clean-main baseline**, before the three changes,
on CPU 3 with warm private caches. There are 31 counter visits and 127 kernel
profiles per program with `perf record -e cycles:k -c 5000003 --call-graph dwarf,8192`.
A second 127-profile pass varies pre-exec PMU phase with a Python wrapper; its
pre-exec and exec-transition stacks are excluded. Published native artifacts
supply Wasm symbol names; no perf-map-writing overhead is added to these runs.
All retained low-rate profiles have no throttle/lost records. Earlier 1 M-period
profiles throttled and are excluded entirely.

**The cycle subdivisions are estimates, not a precise census.** Short processes
and per-thread counter resets make fixed-period attribution phase-sensitive:
383/1,259 fixed-pass samples (empty/page), 352/1,234 jittered target samples.
The fixed shares are scaled to the independent kernel-cycle median; the jitter
pass uses sample count × period / runs and is not renormalized. Its totals are
13.86/48.58 M versus independent medians **17.58/51.20 M**. The table gives the
range between those two estimates, **not a confidence interval**. Empty's
unresolved amount and loader attribution are especially large. Independent
kernel instruction medians are recorded in the linked data.

| Kernel cause | Empty, M cycles (estimate range) | Page, M cycles (estimate range) | Evidence and what could remove it |
| --- | --- | --- | --- |
| Read destination faults | 0–0.04 | 7.4–12.0 | Fault handling below `read`/`_copy_to_iter`, including source and link-header buffers. Mapping/borrowing the records instead of reading into owned buffers can remove touches and copies; Part 1 only avoids expanding descriptors. |
| Other anonymous demand-zero faults | 2.48 | 11.8–13.0 | Type registry, postcard metadata, `ScriptUnit::with_fields` names, memset and guest/allocator storage. Reuse immutable Module work (already done in real hosts); avoid/defer metadata/name materialization. GC/linear/allocator pages are not individually separated here. |
| ELF relocation-image faults | 2.1–5.3 | 1.9–4.6 | Loader relocation stacks, including first file access and private writes. A long-lived process pays once. No loader or binary-layout change is built here. |
| Other file-backed faults | 2.4–4.0 | 3.2–5.0 | CLI/shared-library/native-artifact code and metadata pages. Warm file cache still needs PTEs. Reusing published mappings removes repeated work; unused native text is already demand paged. |
| Other fault paths | 1.2–1.7 | 4.1–4.2 | Fault handler stacks without a resolved deeper subtype; do not reassign these to GC or CoW. |
| Copy-on-write fault paths | 0.09–0.20 | 1.9–2.4 | `do_wp_page`/`wp_page_copy`, including guest own-entry/feedback writes and allocator pages. Fewer/later writes can avoid breaks; read-prefaulting does not remove a later CoW write. |
| Explicit munmap | 0.05–0.55 | 3.2–4.1 | Wasmtime Mmap/CodeMemory/Arc destruction. Retain Modules across Stores; CLI skips redundant explicit cleanup but final OS reclamation remains. |
| Read work excluding fault samples | 0.24–0.37 | 2.0–2.4 | VFS/read and copy work outside classified fault stacks. Avoid reads/copies or reuse an existing mapping. |
| File lookup/metadata/close | 0.31–1.65 | 0.81–1.65 | Cache open/stat/LRU timestamps, paths, file descriptors. Fewer cache records/lookups or retained open images can avoid some; no weaker source keys. |
| mmap | 0.46–0.91 | 0.41–0.51 | Loader, Wasmtime image/guard reservations and allocator/thread storage. Reuse mappings or reduce mapping count; virtual reservation bytes are not RSS. |
| mprotect | 0.23–0.47 | 0.53–0.91 | Wasmtime code publishing/read-only views, memory/stack permissions. Reuse already-published Modules; preserve protection and guard semantics. |
| madvise | 0–0.08 (sparse) | 0–0.12 (sparse) | Few samples; ordinary calls are allocator probes and pthread guards/stack release, detailed below. No resolved large Wasmtime-advice cost here. |
| Thread creation | below resolution–0.75 | 0.04–0.83 | Guest thread plus jemalloc background thread. Lazy/suppressed background startup could help short CLI runs; no tier-up/Rayon worker is started in these warm runs. |
| Futex/scheduling | below resolution | 0–0.04 (sparse) | Main-thread waiting has high elapsed syscall time but little sampled kernel CPU. |
| Other kernel | 1.7–1.9 | 5.1–5.7 | Scheduling/entry/remaining metadata and unresolved stacks; deliberately not forced into another row. |
| Thread/process final exit, including final `exit_mmap` | **unresolved** | **unresolved** | No retained fixed-period samples establish this cost. The study's system-CPU exit interval is not converted into cycles or assumed zero. CPU-wide sampling is unavailable. |

Fault paths account for roughly **33–38 M of the page's 51 M measured kernel
cycles** across these estimates. This supports touching/copying less as the
main kernel lead. It does not establish that `MAP_POPULATE` or
`MADV_POPULATE_READ` removes allocation/zeroing/memcg/CoW work; those primarily
move/batch fault handling. The historical bulk-population experiments above
remain diagnostic evidence, not shipped changes.

Data and stack examples: [built-kernel.json](startup-lazy/built-kernel.json),
[built-kernel-jitter.json](startup-lazy/built-kernel-jitter.json). The software
fault-address event includes kernel-origin read-buffer faults (`page-faults`,
not `page-faults:u`). Two 63-process passes at period 257 join addresses to the
latest MMAP2; the second varies pre-exec fault phase and excludes wrapper samples.
None throttled. These are sampled weighted estimates, not exact counts:

| Faulting mapping | Empty faults/process, estimate range | Page faults/process, estimate range |
| --- | --- | --- |
| CLI ELF image | 400–473 | 424–481 |
| Shared libraries/loader | 0–110 | 0–82 |
| Native cached artifacts | 41–143 | 114–175 |
| Private placed-script data mapping | no samples | 273–277 |
| Anonymous/other (read buffers, decoded metadata, GC, linear memory, stacks) | 469–592 | 3753–3900 |
| Separately identified main stack | no samples | 0–4 |

Sampling aliasing and missing early samples/per-thread tails are visible when
comparing against complete rusage fault totals; a zero sampled row is not zero actual faults.
The private-file row includes CoW-backed pages: mapping identity alone is not a
CoW census. The cycle profile distinguishes CoW handler stacks, but cannot join
each sampled kernel cycle to a fault data address. Exact GC-versus-linear versus
host-anonymous attribution remains open. See [built-faults.json](startup-lazy/built-faults.json)
and [built-faults-jitter.json](startup-lazy/built-faults-jitter.json).

Median syscall counts and **elapsed** times from seven visits:

| Call | Empty count / elapsed ms | Page count / elapsed ms |
| --- | --- | --- |
| read | 26 / 0.058 | 32 / 1.903 |
| mmap | 41 / 0.087 | 48 / 0.118 |
| munmap | 16 / 0.064 | 16 / 0.474 |
| mprotect | 19 / 0.075 | 38 / 0.113 |
| madvise | 5 / 0.015 | 5 / 0.015 |
| clone3 | 2 / 0.048 | 2 / 0.056 |
| futex | 6 / 3.991 | 4 / 13.701 |

These elapsed times overlap across threads and include descheduling/tracing;
they are neither additive CPU time nor a substitute for the cycle table.
An untimed argument trace identifies the five ordinary advice calls: jemalloc's
two 4 KiB `MADV_DONTNEED`/`MADV_FREE` capability probes, two 4 KiB
`MADV_GUARD_INSTALL` pthread guards, and about 16 MiB `MADV_DONTNEED` when the
completed guest stack is released. The created stacks reserve about 8 MiB
(jemalloc background) and 16 MiB (guest); these are not resident-byte counts.
A separate `strace -k` caller trace corroborates jemalloc pages_boot/background
startup, pthread guards and Wasmtime code/memory-map callers. That much slower
trace triggers extra background decay purges, so its counts/times are excluded
from the table. No ordinary advice call is attributed to Wasmtime without such
evidence. [built-syscalls.json](startup-lazy/built-syscalls.json) keeps all medians.

### Built verification, remaining costs and handback

Each requested test target ran in the foreground under `timeout --kill-after=30s
3000s`, through the agent wrapper's memory-capped scopes (4 GiB build, 8 GiB
test, swap disabled). The full regression and library targets were repeated
after the final stack-accounting fix; CLI and both corpus runs already include
that fix. No Test262 runner/campaign was run; `test262` in a Cargo profile or
build path is the required shared build configuration.

| Check | Result |
| --- | --- |
| `scripts/agent-cargo.sh test --test js_regressions` | 774 passed, 0 failed, including the new Node-output fixture |
| `scripts/agent-cargo.sh test --lib` | 522 passed, 24 ignored, 0 failed |
| `scripts/agent-cargo.sh test --test cli` | 22 passed, 0 failed |
| threshold 2 + `FERROSCRIPT_CHECK_ENCODE=1`, ignored `tier0_js_corpus` | 1548 cases, 129053 interpreter entries, 8398 compilations, 0 failures |
| threshold inf + check-encode, same corpus | 1548 cases, 14932586 interpreter entries, 0 compilations, 0 failures |
| Forced eager restored-unit test (`FERROSCRIPT_ENCODED_DESCRIPTORS=0`) | Passed; both sequential Stores really promote hot functions |
| Release A/B workload outputs/status/stderr | All 46 match across tiered/native and API arms (only BENCH init/setup clock fields excluded); separate Node oracle matches exactly |
| CLI fast/full SIGINT and external timeout | Both SIGINT -2 with identical output; both timeout status 124 |
| CLI allocator statistics and perf maps | Both modes print complete jemalloc stats; both maps contain 10046 entries including runtime start |
| Library run with CLI fast-exit environment enabled | Diagnostic confirms `stores released`, never retained |
| `python3 scripts/agents.py check --path .` | Passed after all report/data/script changes |

The CLI regression also checks uncaught error, unhandled rejection, normal and
microtask output, fuel exhaustion and absence of a Node `process` exit API,
plus publication/replay of the first-call deferred-bodies cache. Cache writes
close before the process boundary; perf maps use direct file writes. C atexit
hooks are preserved with `std::process::exit`. Full teardown stays available for
leak checking and ordinary library Store drop; memory-trim/release entry points
are unchanged. The source-accounting regression verifies exact registry bytes
after both stack-position paths initialize the same Unicode line index and then
release its final hold. The existing descriptor validation/fallback tests and
the two-store replay cover format identity and actual cold-descriptor tier-up.

Core parts are separate commits: encoded restore `cbf07d13`, CLI exit `aa8a39ec`,
source identity `bca04ae3`; follow-ups keep small restores unchanged, require real
tier-up in both policies, and complete stack-line ownership accounting. No new
record format is substituted for legacy descriptors. No weak source key, global
process-exit leak policy in library use, or runtime Module cache is introduced.
The two real embedders already retain their runtime Module.

Remaining eager/copy costs are intentional and measured above: owned header and
name/free/context metadata, one retained descriptor byte copy, source/reflection
ownership, Wasmtime canonical registration/owned metadata on each new Module,
and ordinary library Store/GC release. Encoded lookup decodes a descriptor when
requested; it is not an all-runtime zero-copy archive. Identity hints add exact
source bytes to the disk/file cache and require a complete warm comparison.
CLI exit postpones reclamation to the OS rather than making it unnecessary.

Not completed in this implementation follow-up: exact final-exit kernel cycles,
GC/linear/host-anonymous per-VMA cycle accounting or production cold-file-cache
cohorts (the earlier study contains cold-file diagnostics), registry snapshots, read-in-place Wasmtime metadata, lazy globals or
per-function native linking. No wall saving is assigned to those unbuilt ideas.
No merge of another feature branch, push, stash or protected gate/ledger change
was made. The old diagnostic patch remains historical and must not be applied
to this clean-main branch. Final sync, forbidden-file and agents-check receipts
are recorded with the production manifest in this directory.

Final sync: `git fetch origin && git merge origin/main` reports already up to
date at `88555121f7978e7d48a2164e6cef7e901c674515`. The forbidden
`src/web_builtin_sources.json` is absent. The final agents check, JSON parsing,
relative report links and the 100 KiB per-file cap all pass. Exact binary/input
hashes, cohort loads and check-log hashes are in
[built-manifest.json](startup-lazy/built-manifest.json); all large logs/profiles
stay in target. The branch is `agent/startup-build`; no push was made.


---

Raw evidence files over 30 KiB that this note links to are not on `main`, to keep the repository small. They are on branch `agent/startup-build` at commit `6caa5b22`.
