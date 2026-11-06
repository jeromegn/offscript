# Host executable startup residency

Base: `1bda795f`, branch `agent/mem-retained`. This session clusters the
optimized Linux x86-64 CLI's startup text. Runtime units, cache formats, JS
semantics, allocator policy, and the bounded compiler warm pool are unchanged.
Evidence is under `target/mem-retained/session8/` (uncommitted).

## Attribution

The reference CLI's cached `print(0)` faults on **183 host text pages**, but
**2,832 pages / 11,328 KiB** of its executable text are resident at exit.
Linux file fault-around maps neighboring pages: resident symbol coverage is
not evidence that those functions executed. Resident neighboring code includes
Boa AST/parser (~670 KiB), Cranelift (~500 KiB including its adapter), and
unneeded native lowering/passes. Intl/Temporal are already lazy; their payloads
are not responsible for this floor. The host manifest is already binary postcard.

Used `perf record -e page-faults -c 1 -d`, resolved DSO offsets against ELF/nm,
and read the present bits of `/proc/self/pagemap` for each executable mapping.
Self-smaps snapshots cross-check resident totals. This measures process PTEs,
not `mincore`'s shared file-cache residency. Diagnostic preload helpers live
only in scratch; none is loaded during the counter/RSS measurements.

For a diagnostic with less fault-around ambiguity, alternate MADV_RANDOM and
MADV_NORMAL on successive text pages, splitting the VMA into 4 KiB ranges.
This is **only a profiling technique**, never a shipped paging policy. It
exposes 837/970 text page faults for print/dom, respectively. First-fault symbol
families include:

| Family | print pages | dom pages |
| --- | ---: | ---: |
| Ferroscript | 161 | 195 |
| Wasmtime | 116 | 116 |
| core + alloc + std monomorphs | 243 | 274 |
| hashbrown | 45 | 57 |
| oxc parser + semantic + visitor | 54 | 105 |
| Wasmtime environ + internal core | 46 | 46 |
| postcard, including borrowed reader | 20 | 20 |
| Cranelift codegen + adapter | 13 | 13 |

These are first-fault attribution, not a complete function execution census.
Cranelift includes compiler-settings/metadata work; this does not imply native
compilation of the script. No Boa, ICU/Intl or Temporal family receives a text
fault in this diagnostic. The dominant useful work is loading/validating runtime
artifacts, Wasmtime type registration, manifest decoding, allocation and oxc.

## Change and cost

`link/host-startup.ld` has 1,307 optional function-section placement hints from
cached print/dom profiles and subsequent passes exposing previously covered
neighbors. A small build script enables it only for opt-level 3 Linux x86-64
`ferroscript` binaries. Libraries, other binaries, development builds and other
architectures retain their existing linking. GNU-compatible `INSERT BEFORE`
keeps every unmatched section in its usual relative order. No code is removed.
Set `FERROSCRIPT_HOST_STARTUP_LAYOUT=0` at build time to opt out.

Rust crate disambiguators and optimizer suffixes are wildcards. Changed names or
instantiations can miss safely and fall back to ordinary placement; refresh the
profile after significant startup/compiler/toolchain changes. This is checked-in
linker metadata, not embedded data, a runtime cache, or a new retained allocation.
The total host text grows only **1,190 bytes** (47,529,840 -> 47,531,030), from
alignment/branch layout. The executable grows 1,208 bytes; rodata size is unchanged.
The win is resident pages, not a smaller native program.

`bench/tier0/host-text-profile.py` streams perf samples, maps offsets using the
ELF executable segment and nm, and emits the linker fragment. Example refresh:

```
perf record -e page-faults -c 1 -d -o target/startup.data -- CLI run --tiered SOURCE
python bench/tier0/host-text-profile.py --binary CLI \
  --perf-data target/startup.data --existing link/host-startup.ld \
  --output target/host-startup.ld
```

Seed that exact executable's runtime and fixed engine artifacts first; cache
keys include its path/inode/build. Use private source-cold cache copies. Inspect
the new hints and repeat residency/counter checks before replacing the fragment.

## Measurements

One compiler/Rayon thread, CPU 10, cached runtime/fixed engines, source cold.
Direct `taskset` + CLI wait4 medians of three paired runs (no perf/preload):

| Workload | Peak RSS KiB before -> after | Minor faults before -> after |
| --- | ---: | ---: |
| print(0) | 25,164 -> **21,068** | 1,974 -> **1,892** |
| dom-shim.js | 26,544 -> **22,836** | 2,144 -> **2,074** |
| dom + base page | 132,656 -> **132,328** | 28,420 -> **28,399** |

Repository `bench/tier0/e2e.py`, three runs per binary, with additional perf
cycles/fault counters (its wait4 accounting includes the perf wrapper):

| Page counter | Before | After | Change |
| --- | ---: | ---: | ---: |
| Instructions | 1,219,263,836 | 1,219,192,540 | -0.006% |
| User cycles | 1,411,914,677 | 1,345,510,659 | -4.70% |
| Perf faults | 27,459 | 27,398 | -0.22% |
| Peak RSS KiB | 133,728 | 131,872 | -1.39% |
| wait4 minor faults | 29,971 | 29,938 | -0.11% |

Nine paired small-run repetitions confirm print/dom instructions +0.15%/+0.13%,
cycles -3.63%/-8.50%, and perf faults 1,665 -> 1,587 / 1,832 -> 1,762.
An earlier three-run print cycle result varied in the opposite direction; the
host is shared. Treat cycle speedups as provisional, not precise savings.

PTE-present host text at exit, separate instrumented runs:

| Workload | Pages before -> after | KiB before -> after |
| --- | ---: | ---: |
| print(0) | 2,832 -> **1,718** | 11,328 -> **6,872** |
| dom-shim.js | 3,027 -> **1,891** | 12,108 -> **7,564** |
| page | 5,438 -> 5,796 | 21,752 -> 23,184 |

The page executes native compilation, exposing additional neighborhoods in the
new layout. Its final text residency grows 1.4 MiB despite unchanged peak RSS
and fewer faults; this is a remaining cost, not a page-wide residency win.
Small-run read-only host mappings remain about 4.5 MiB. Useful code still spans
many small monomorphs, and long functions bring cold blocks with them. Further
layout expansion has diminishing returns; shrinking native compiler/runtime
metadata or outlining cold blocks needs its own evidence and compatibility work.

## Validation and handoff

The release CLI passes exact-output checks for tier0-deferred-name-integrity,
tier0-linked-units, intl-number-format and temporal-zoned at threshold 2; the
name-integrity case also passes whole-module compilation. Fresh private cache
seeding exercises native runtime/engine compilation with the new host layout.
All measured pages return the expected output. Profile generation, formatting,
diff whitespace and agents.py checks pass. No Test262/checkpoint gate was run.
Suggested integrator directories: `language/expressions/call`,
`intl402/NumberFormat`. The integrator owns main-relative quiet gates and broader
correctness. The next step is to gate this CLI placement win, not enlarge the
profile without measurements; library-embedding host layout is still unchanged.
