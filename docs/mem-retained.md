# Startup floor: allocator policy and rejected packed names

Branch `agent/mem-retained`; trunk merged at `6fc84d2c`.
Retains `0b07942e` (owned runtime-cache reads) and `cc2d21d8`
(opt-in glibc preparation profile). This session adds a decoding regression and
records a rejected optimization; it makes no production runtime change.

## Floor attribution

Original matching-build, first-stdout smaps at `9ac4339f` are retained in
`target/bowser-floor/{probe-main,cli-main}/live.smaps`.
Resident KiB, Bowser probe / tiered CLI:

| Group | Probe | CLI | Difference |
| --- | ---: | ---: | ---: |
| Host executable code | 12,076 | 7,260 | 4,816 |
| Host executable data | 4,592 | 3,080 | 1,512 |
| Native artifacts | 8,356 | 3,932 | 4,424 |
| Runtime manifest | 1,080 | 356 | 724 |
| Anonymous | 4,788 | 3,640 | 1,148 |
| Other | 2,288 | 2,436 | -148 |

The snapshot gap is 12,476 KiB; the historical ~15 MB peak gap includes
layout/timing noise. The probe warms Temporal (796 KiB resident artifact),
Intl (888 KiB), and regex (660 KiB), retains public runtime Wasm bytes and a
larger manifest view, and creates another Store. CLI print uses metadata-only
views and no optional engines. `docs/fault-sites.md` has call-path attribution:
runtime-byte copy 366 pages (already improved), module decode 61, type
registration 50, function references 55, and guest collection 84.

## Allocator result retained from the prior session

`native_allocator::configure_system_allocator_for_preparation()` applies
`mallopt(M_MMAP_THRESHOLD, 4 MiB)`, keeping trimming/top padding unchanged.
It is unsafe and opt-in: glibc documents mallopt as MT-Unsafe, so call only
in single-threaded startup before other threads. A library initializer cannot
safely impose this process-wide policy in a multithreaded embedding.
Explicit glibc environment settings suppress it; other platforms return false.
`probe-glibc-allocator` enables it in the probe before spawning its worker.

Prior isolated nine-pair cold base/TS results: faults 19,093 -> 17,428 and
26,215 -> 24,035; least peak KiB 75,884 -> 71,156 and 101,020 -> 99,684.
Embedding page faults 22,027 -> 20,434, sys 47.8 -> 43.8 ms.
Warm repeated preparation increased faults while lowering retention.
Jemalloc saved more cold faults but raised base/TS peak RSS by 12-16 MiB;
512 KiB/1 MiB oversize settings still raised RSS by 14-18 MiB.
Neither policy warrants becoming an unconditional embedding default.
Raw prior evidence: `target/allocator-floor/`.

## Rejected decoding experiment

Decoded StringPool names previously each owned a Box<str>. The candidate
copies decoder string views into one immutable UTF-8 buffer plus usize ends,
keeping the compact sorted atom index. Serialized bytes and atom indices are
unchanged. Inserting a missing name materializes the established mutable pool;
clones own their strings independently. No cross-engine cache or extra root.
Type canonicalization and Wasm/unit formats are unchanged; no identity bump.

The actual cached runtime has 5,590 names / 150,826 UTF-8 bytes. On this 64-bit
glibc layout, individual string chunks plus fat pointers occupy approximately
329,856 bytes versus 195,546 packed bytes plus ends (both exclude the unchanged
22,360-byte sorted index). This is a layout estimate, not an RSS measurement.
Decoder allocation traffic drops from thousands of individual allocations to
bounded geometric buffer growth. The final exact-size string can realloc;
mutable fallback temporarily owns both representations. No new retention pool.

Scratch, frozen binaries/hashes, raw samples, logs and pool-size parser:
`target/startup-decode/`. Current main references resolve to `41c09d51`.
Measurements use CPU 18 under `/data/ferro-agents/tools/.measure-cpu-18.lock`,
one compiler/Rayon thread, no concurrent builds/tests of this lane.

First isolated nine-pair results (before / packed):

| Workload | Faults | Least peak KiB | Sys ms |
| --- | ---: | ---: | ---: |
| print | 1,969 / 1,978 | 40,228 / 39,644 | 4.84 / 4.81 |
| base | 18,481 / 18,403 | 69,012 / 79,404 | 35.90 / 33.91 |
| TS | 25,824 / 25,743 | 101,736 / 103,892 | 47.76 / 46.75 |

A reversed-order, 21-pair repeat (before / packed):

| Workload | Faults | Least peak KiB | User + sys ms |
| --- | ---: | ---: | ---: |
| print | 2,172 / 2,143 | 31,964 / 32,068 | 14.73 / 14.00 |
| base | 18,603 / 18,570 | 71,820 / 71,704 | 167.89 / 167.86 |
| TS | 25,938 / 25,901 | 97,256 / 97,316 | 252.52 / 252.08 |

The first base RSS gap did not repeat. The repeat's base/TS fault cuts are only
0.18% / 0.14%; RSS and total CPU are effectively unchanged. Preparation
instructions (three pairs, Bowser): base 841.455M -> 845.373M (+0.47%), TS
1,285.426M -> 1,292.327M (+0.54%). These windows exclude startup decoding.
Reduced allocation calls alone do not justify extra representation state and
lookup branches. The candidate was reverted; its patch is retained as
`target/startup-decode/packed-names.patch`. A preliminary relative-work-path
repeat missed all disk caches and was terminated/discarded. Only the absolute
`rss-reversed-fixed.json` repeat above is valid.

Seven-run `vs-quickjs.py` **rejected candidate** / main / QuickJS:

| Workload | Wall s | Peak MiB | Faults |
| --- | --- | --- | --- |
| print | .014 / .011 / .002 | 34.2 / 34.5 / 15.3 | 2,101 / 2,119 / 233 |
| base | .173 / .147 / .164 | 72.9 / 75.4 / 34.9 | 18,530 / 19,073 / 8,603 |
| TS | .226 / .217 / .221 | 98.1 / 97.7 / 66.2 | 25,862 / 26,386 / 16,638 |
| CLI page | .163 / .161 / .153 | 65.1 / 66.5 / 35.1 | 16,595 / 17,112 / 8,652 |

QuickJS columns come from the candidate run. Host conditions differed between
runs: main's QuickJS base was .145 s. Main comparisons include merged trunk,
so their reductions cannot be attributed wholly to this decoding experiment.
No broad wall-time or RSS win is established.

## Checks and next target

Focused string-pool regression covers Unicode/empty strings, duplicate
interning, stable atoms, cloning after original drop, mutation and exact wire
roundtrip. Wasmtime quick serialize/link/run and every supported collector's
non-collecting-import checks pass on the candidate. Test262 `language/statements/debugger`
passes 4/4 both normal and optimized on the candidate. The restored production
code also passes the focused regression (1/1) and optimized debugger (4/4).
Agent check and diff check pass.
An accidentally unfiltered lib run was terminated; no full gate was completed.

No new runtime win is claimed. Do not enable the packed decoder or treat its
main-relative results as this branch's shipped behavior. The old startup
allocator profile remains opt-in, with the previous tradeoffs above.

Most of the floor is host/native code, not decoded names. Any broader decoded
metadata sharing must preserve engine-specific canonicalized type identities.
Do not count fewer allocation calls as proof of lower resident memory.
