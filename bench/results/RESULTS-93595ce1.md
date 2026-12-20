# Benchmark results: Offscript at trunk 93595ce1

Offscript (release build of `test262/trunk` 93595ce1: batches 41 and 42, the GC fast path, native Map/Set, global
read caches, native JSON, compiler throughput, cached page units) against the three engines the scoreboard compares with:
QuickJS-NG built like Bowser's page engine (native), V8 jitless (Node.js v26.13.0 `--jitless`) and Hermes v0.13.0 with
ahead-of-time bytecode. The baseline this is compared with is `bench/results/baseline.json`, measured at 3662c9d and
written up in `bench/results/RESULTS-3662c9d.md`. The raw scoreboard of this run is `bench/results/trunk-93595ce1.json`.

How it was run (and why it is cheap to repeat):

* Only Offscript was measured. The reference engines' numbers are those of `baseline.json`, reused after
  `bench.py run` checked, per workload and engine, the SHA-256 of the assembled script and of the engine's binaries
  against hashes recorded with the results (`bench.py backfill-hashes` added them to the baseline from this checkout,
  whose workloads and engine binaries are the ones that were measured). A mismatch refuses the merge. QuickJS-in-Wasm
  and V8 with JIT were dropped from the rerun and from the rankings.
* Offscript was built in a separate worktree and target directory at trunk 93595ce1 (`cargo build --release`),
  and measured with the same harness as the baseline: user-space instructions first, then cycles, at least five runs per
  workload (three for slow units) pinned to one core, two workloads at a time (`--jobs 2`, `nice`), host load average 28-35.
  **Wall-clock numbers were taken on a loaded host** and are indicative only; the instruction and cycle columns are the
  scoreboard (instruction counts repeat to within 0.01%).
* Trunk's CLI keeps each unit's native code in its cache and maps it on later runs. Counted runs therefore map cached
  native code (a cached visit); the **cold** Wasmtime compile of each unit is measured separately, with the unit's cache
  entry removed, three times (once for units over 15 s). Peak RSS is consequently a cached visit's, where the baseline's
  was measured in a process that also compiled the unit (and, with `OFFSCRIPT_TIMINGS` resetting the kernel's peak
  counter at every phase, after the compile): the memory columns do not compare directly. The cold run's peak RSS is
  reported next to them.


## What changed since the baseline

Offscript's change per workload is in the last table of this file (`bench.py compare`). Geometric means over the
workloads both runs measured:

| | instructions per iteration | cycles per iteration | wall per iteration (loaded host) | peak RSS (cached visit against compile-in-process, see above) | compile instructions | Wasmtime cold compile | native code | cached start |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| trunk 93595ce1 against 3662c9d | -23.3% | -25.8% | -29.0% | -45.8% | -10.7% | -33.2% | -19.4% | -52.4% |

The gap to each engine, on the 46 iterating workloads both runs measured (geometric mean of Offscript over the
reference; the references did not change):

| reference | instructions: baseline | trunk | cycles: baseline | trunk |
| --- | ---: | ---: | ---: | ---: |
| QuickJS-NG | 4.26x | **3.27x** | 3.25x | **2.30x** |
| V8 jitless | 11.12x | **8.54x** | 9.12x | **6.44x** |
| Hermes (37 workloads it can run) | 5.68x | **4.27x** | 4.84x | **3.34x** |

* **Large wins**: `micro-json-parse` -98% instructions and `micro-json-stringify` -90% (native JSON; Offscript is now
  ahead of QuickJS and Hermes on both: 0.6x and 0.3x of QuickJS's cycles), `app-json` -72%, `app-mapset` -58% (native
  Map/Set), `micro-global-vars` -44% (global read caches), `app-number` -28%, `app-generators` -25%, `micro-int-math` -21%,
  `zoo-splay` -20%, `app-eventloop` -18%.
* **Compile**: `octane-pdfjs` compiles with 70% fewer instructions (13.3 s to 1.3 s CPU, Wasmtime 12 s to 1.7 s, native code
  20 MB to 7 MB), the YouTube scripts with 25% fewer (compiler peak 1.1 GB to 0.83 GB, native code 93 MB to 63-66 MB,
  Wasmtime 29-32 s to 19-22 s), the TypeScript compiler with 16% fewer (Wasmtime 99 s and 5.1 GB to 64 s and 3.5 GB).
  `octane-mandreel` did not improve (compile instructions -3%).
* **Regressions** (instructions): `micro-array-callbacks` +18% (cycles +22%), `app-proxy` +15% (+17%), `micro-arrays` +8%;
  cycles `zoo-richards` +20% (instructions -1%, so a change in IPC or load, not in work), `octane-gbemu` +8%. The first
  three are the workloads dominated by `variablemap_get` (43%, 36% and 30% of their profiles).
* **Still failing**: `octane-earley-boyer` does not compile (legacy octal escapes), and `octane-code-load` runs 80 iterations
  (400 MiB) but fails before 200 with "Dynamic compilation of this source is not supported". Everything else the baseline
  could not run (`app-proxy` digest, terser, prettier, the TypeScript compiler) now runs with the digest QuickJS gives.


## Where Offscript stands

Offscript over each engine, geometric mean over the workloads both ran (higher is worse for Offscript; wall time is from
the loaded host; peak RSS is a cached visit's):

| reference | workloads | instructions per iteration | cycles per iteration | peak RSS | wall time per iteration (loaded host) | workloads where Offscript is faster (wall) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| QJS | 52 | 3.44x | 2.35x | 5.16x | 2.33x | 5 of 49 |
| V8 jitless | 52 | 8.90x | 6.50x | 0.78x | 6.26x | 1 of 49 |
| Hermes | 38 | 4.27x | 3.34x | 4.12x | 3.30x | 3 of 37 |

By cycles, Offscript is ahead of QuickJS on four workloads (`micro-json-parse`, `micro-json-stringify`,
`zoo-navier-stokes`, `zoo-crypto`), level on `tooling-marked`, and behind it by 1.2x to 36x on the rest; it is ahead of
Hermes on `micro-json-parse`/`stringify`, level on `zoo-navier-stokes`, and behind V8 jitless everywhere except
`zoo-navier-stokes` (0.8x of its cycles); the two JSON micro workloads are 1.7x and 2.2x behind it.

## Ranked losses against QuickJS-NG, V8 jitless and Hermes

Ordered by **estimated effect on real page code** = (share of Offscript's cycles that a family of runtime functions takes
in real code) x (the part of those cycles that matching the best reference would save, 1 - 1/ratio). Real code is the
tooling workloads (acorn, esprima, @babel/parser, terser, prettier, marked, uglify-js, csso, postcss, source-map, the
TypeScript compiler) and Octane's TypeScript compiler and pdf.js, weighted 2/3, and the Wasm part of a cached YouTube
visit, weighted 1/3. Shares come from `perf record` of the execution of each workload on this build
(`bench/results/profiles-93595ce1/`, `bench.py profile`; the page's from `bench.py page --profile`); a function belongs to
a family by its name (`bench.py effects` has the patterns). The ratio is Offscript's cycles over the best reference's,
as a geometric mean over the workloads that exercise the family (listed in `FAMILY_EVIDENCE`). Micro workloads only
explain causes. Profiles have no call graphs (`perf_event_paranoid` is 2), so which JavaScript construct calls a shared
function is inferred from the source and from micro workloads. Both factors are estimates; the ordering is more robust
than the percentages.

| rank | family | tooling and Octane real code: share of cycles | page visit: share of cycles | weighted share | loss ratio (cycles, vs best reference) | estimated effect: share of Offscript's cycles recoverable |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | name-keyed variable and global lookup | 18.6% | 32.0% | 23.1% | 13.48x | 21.4% |
| 2 | property access: hash lookups, prototype walk, stores | 38.1% | 2.0% | 26.1% | 4.27x | 20.0% |
| 3 | RegExp: engine and subject copy | 12.7% | 0.0% | 8.4% | 16.99x | 8.0% |
| 4 | call dispatch | 13.4% | 0.2% | 9.0% | 3.64x | 6.5% |
| 5 | GC: Wasmtime copying collector | 5.6% | 0.0% | 3.7% | 3.33x | 2.6% |
| 6 | numbers: boxing, conversion, operators | 5.1% | 0.2% | 3.5% | 3.75x | 2.5% |
| 7 | strings | 1.8% | 3.0% | 2.2% | 7.39x | 1.9% |
| 8 | JSON, collections, array and generator built-ins | 0.7% | 0.3% | 0.5% | 7.23x | 0.5% |
| 9 | other runtime Wasm | 3.0% | 1.8% | 2.6% | - | 0.0% |
| 10 | host (Wasmtime runtime, libc, allocator) | 0.5% | 0.0% | 0.4% | - | 0.0% |
| 11 | compiled JavaScript (the program) | 0.6% | 0.2% | 0.4% | - | 0.0% |

The per-workload shares behind the first two columns are in the appendix.

The estimate leaves out one cost that only a page has: **compiling the inline scripts** (below). It is 43% of a
cached YouTube visit's cycles (0.69 of 1.62 G), about 6x what QuickJS spends parsing and running the same scripts (0.12 G cycles), so
recovering it would be worth about 36% of a visit and ranks third in the weighted list (1/3 x 43% x (1 - 1/6) = 12%, between property access and RegExp).

| # | Loss | Evidence on this build (cycles; instructions in the tables below) | Mechanism and first-pass profile |
| ---: | --- | --- | --- |
| 1 | **Name-keyed variable lookup** (scope chains and globals) | the largest family in `tooling-typescript-transpile` (77% of its samples), `app-classes` and `app-functional` (44%), `tooling-prettier` (40%), `octane-pdfjs` (32%), and **78% of the Wasm execution of a cached YouTube visit (32% of all its cycles)**. `micro-array-callbacks` 36x QuickJS (19x Hermes, 83x V8 jitless), `app-proxy` 12x, `micro-arrays` 12x, `app-classes` 4.9x, `app-functional` 4.0x | `variablemap_get` 30-44% of those profiles, with `get_variable_slow`, `fs_global_own_property_index`, `fs_scope_read`. `variablemap_get` (`vendor/jawsm/src/wasm.rs:28790`) scans a non-global scope's entries linearly behind a 512-entry direct-mapped slot cache; globals go through `fs_global_slot`. The array callbacks (`map`, `filter`, `forEach`, `reduce`, `sort`), `Proxy` and `Reflect` are prelude JavaScript, which reaches its helpers this way, and so does code that calls globals by name. Callers are not visible; a micro test of 64 distinct reads from a 4,000-variable scope is fast, so the slow paths are scopes the binding optimizer leaves name-keyed (a micro test that declares 16,000 globals takes 351 ms against 2 ms for 1,000) |
| 2 | **Property access: hash lookups and prototype walks** (no shapes, no inline caches) | 59-73% of `tooling-acorn`, `tooling-babel-parser` and `octane-typescript`; 36-48% of terser, esprima, source-map, csso. `tooling-babel-parser` 2.9x QuickJS (5.1x instructions), `octane-typescript` 2.4x (4.2x), `tooling-acorn` 1.2x (3.4x), `zoo-deltablue` 1.8x | babel: `propertymap_get` **35%**, `fs_get_property_value_walk` 10.5%, `get_value_of_property` 2.7%; acorn: `propertymap_get` 15.5%, walk 10.3%. Every named access is a hash lookup plus a prototype-chain walk |
| 3 | **Compiling inline scripts** (page visits) | the three inline scripts add 0.87 G of a cached YouTube visit's 1.62 G cycles and 74 of its 150 MiB; compiling them is 0.69 G of that, against 0.12 G for QuickJS to parse and run the same scripts | see the page breakdown: our parse and lowering, hashing, allocation and copies, then Wasmtime's compile |
| 4 | **RegExp**: engine and subject copy | `tooling-postcss` 5.7x QuickJS (14x V8 jitless), `octane-regexp` 1.7x (11.5x V8 jitless), `tooling-marked` level with QuickJS but **29x V8 jitless** | postcss: the RegExp family is 60% of its samples, led by `fs_regex_write_units`, 52% of its samples (the subject string is copied one UTF-16 unit at a time whenever it differs from the previous one); marked: 99% in the engine (`wasm[0]::function[182]`) |
| 5 | **Call dispatch** | 13% of real-code cycles; `zoo-richards` 1.6x, `zoo-deltablue` 1.8x, `micro-calls` | `fs_call_scalar_explicit` 8-22% of profiles (about 170 instructions per generic call, `docs/typescript-hints.md`) |
| 6 | **GC, number boxing, strings** | GC 5.6% of real-code cycles, numbers 5.1%, strings 1.8%. `micro-strings` 4.1x, `app-number` 2.2x, `micro-int-math` 1.6x, `zoo-splay` 1.5x | `collect_increment`, `forward`, `scan_field`; `fs_box_number`, `mod_op` (31% of `micro-int-math` on the baseline: `%` is binary long division on boxed values) |
| 7 | **Array built-ins** (`push`, `pop`, `shift`, `unshift`, `splice`) | `micro-array-push` 12x, `micro-array-queue` 7.3x (a 20,000-element queue drained with `shift` took 8.2 s against 42 ms on the baseline), `micro-arrays` 11.5x; almost absent from the real-code profiles (0.5% in the JSON, collections and built-ins family) | prelude spec algorithms in JavaScript: `fs_call_scalar_explicit` 22%, `operator_in` 12.6%, `fs_get_numeric_index` 11%, `fs_set_numeric_index` 9.7% |

Where Offscript is now **ahead or level** on cycles: `micro-json-parse` (0.6x QuickJS) and `micro-json-stringify` (0.3x), `zoo-navier-stokes`
(0.6x), `zoo-crypto` (0.9x), `tooling-marked` and `tooling-acorn`/`tooling-esprima` within 1.2x of QuickJS. By group, the geometric mean of the cycle ratio
against QuickJS is 1.18x on the Zoo programs, 1.91x on Octane, 2.23x on the tooling workloads, 3.01x on the application workloads and 3.02x on the micro
workloads.


## The YouTube watch page as Bowser would run it on a cached visit

`bench.py page` runs the page's scripts the way trunk's `offscript run a.js --inline b.js ...` does: the external scripts
(the DOM shim, `base.js`, `network.js`, `scheduler.js`, `spf.js`, the intersection observer) are cached units, mapped from the
CLI's cache and linked largest first; the three inline scripts (`inline0.js` with `ytcfg.set({...})`, `inline1.js`
`ytInitialData`, `inline2.js`) are compiled at their turn, by our compiler and then by Wasmtime. One core, five warm runs after
one that fills the cache, phases from `OFFSCRIPT_LOAD_TIMINGS`, instructions and cycles from `perf stat`, the split of
samples from `perf record` (cycles and instructions, symbols classified by `classify_page_symbol`). The same page as one
QuickJS script costs 1.95 G instructions and 1.31 G cycles (0.12 G of them for the inline scripts) in 276-300 ms and 37 MiB;
V8 jitless 0.76 G instructions, 0.57 G cycles, 169 ms, 84 MiB.

### Cached visit to the YouTube watch page, by variant (median of 5 warm runs after one cold run; one core)

| variant | wall ms (min) | map runtime + instantiate ms | link scripts ms | scripts ms (compile inline + run) | instructions G | cycles G | peak RSS MiB | anon / file MiB after scripts | units mapped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| full page | 469 (427) | 9.7 | 35.0 | 369.5 | 3.51 | 1.62 | 150 | 78 / 73 | 6 |
| external scripts only | 211 (185) | 8.2 | 31.5 | 136.3 | 2.25 | 0.75 | 76 | 26 / 50 | 6 |
| shim + base.js | 238 (202) | 8.9 | 24.9 | 143.8 | 2.19 | 0.74 | 73 | 25 / 48 | 2 |
| shim only | 153 (42) | 13.2 | 0.0 | 0.0 | 0.05 | 0.04 | 23 | 0 / 0 | 0 |

First visit of the full page (runtime cached, none of the page's scripts): 51.2 s wall, 1,845 MiB peak RSS, 304 G instructions, 216 G cycles.

### Resident memory after each phase of the full page (MiB anon + file, peak so far)

| phase | ms | anon MiB | file-backed MiB | peak MiB |
| --- | ---: | ---: | ---: | ---: |
| engine | 3.1 | 5.1 | 7.2 | 12.3 |
| bootstrap native | 0.9 | 5.2 | 9.8 | 15.0 |
| runtime native | 3.0 | 6.5 | 10.8 | 17.2 |
| instantiate | 2.7 | 7.1 | 19.1 | 26.3 |
| link scripts | 35.0 | 21.5 | 26.7 | 48.2 |
| scripts | 369.5 | 77.5 | 73.0 | 150.5 |

### Samples by part of the visit (user space, `perf record`, one warm run)

**cycles:u** (G, share, and the part not present when the three inline scripts are left out)

| part | G | share | attributable to the inline scripts (G) |
| --- | ---: | ---: | ---: |
| Wasm: top-level execution | 0.610 | 37.7% | 0.000 |
| native support (allocator, hashing, collections) | 0.491 | 30.3% | 0.354 |
| our compile (inline scripts) | 0.319 | 19.7% | 0.291 |
| map and link | 0.065 | 4.0% | 0.000 |
| Wasmtime compile (inline scripts) | 0.063 | 3.9% | 0.050 |
| other | 0.028 | 1.7% | 0.000 |
| host crossings and Wasmtime runtime | 0.019 | 1.2% | 0.000 |
| Wasm: regex engine | 0.017 | 1.0% | 0.000 |
| GC | 0.007 | 0.4% | 0.000 |

**instructions:u** (G, share, and the part not present when the three inline scripts are left out)

| part | G | share | attributable to the inline scripts (G) |
| --- | ---: | ---: | ---: |
| Wasm: top-level execution | 1.452 | 41.4% | 0.000 |
| native support (allocator, hashing, collections) | 1.050 | 29.9% | 0.807 |
| our compile (inline scripts) | 0.642 | 18.3% | 0.577 |
| Wasmtime compile (inline scripts) | 0.140 | 4.0% | 0.114 |
| map and link | 0.104 | 3.0% | 0.000 |
| other | 0.055 | 1.6% | 0.000 |
| host crossings and Wasmtime runtime | 0.033 | 0.9% | 0.000 |
| Wasm: regex engine | 0.031 | 0.9% | 0.000 |
| GC | 0.003 | 0.1% | 0.000 |

What it says, for a cached visit (469 ms wall, 427 ms at best, on a loaded host; 3.51 G instructions, 1.62 G cycles,
150 MiB peak RSS):

| part | time | cycles (share) | instructions (share) | memory |
| --- | ---: | ---: | ---: | --- |
| map and instantiate the runtime (engine, bootstrap and runtime native code, instantiate) | 10 ms | 0.065 G (4%) with linking | 0.10 G (3%) | 7 MiB anonymous, 19 MiB file-backed (mapped native code) after instantiate |
| link the six cached external units (map each from the cache, link names and tables) | 35 ms | included above | included above | 21.5 anonymous, 27 file-backed after linking |
| **top-level execution of the six external scripts** (Wasm) | about 136 ms (the visit with only the external scripts takes 211 ms, 136 of them in the scripts phase) | 0.61 G (38%), of which 78% `variablemap_get` | 1.45 G (41%) | 26 anonymous and 50 file-backed MiB after running them |
| **compiling the three inline scripts, ours** (parse, lower, passes, print, WAT parse) plus the allocator, hashing and copies it drives | about 230 ms with Wasmtime's part | 0.29 G (18%) + 0.35 G (22%) native support | 0.58 G (18%) + 0.81 G | +74 MiB (anonymous 26 to 78) |
| Wasmtime's compile of the three inline units | within the 230 ms | 0.05 G (3%) | 0.11 G (3%) | |
| GC | | 0.007 G (0.4%) | 0.003 G | the heap is 2 MiB; the visit hardly allocates |
| host crossings and the rest of Wasmtime's runtime | | 0.019 G (1.2%) | 0.033 G (0.9%) | |
| regex engine (Wasm) | | 0.017 G (1.0%) | 0.031 G (0.9%) | |

* A cached visit is **1.2x QuickJS's cycles and 1.8x its instructions, 1.5x its wall time, and 4x its memory** (150 MiB
  against 37), and 2.8x V8 jitless's cycles. Without the inline scripts it would be 0.75 G cycles, **0.6x QuickJS's**
  (the external scripts alone cost QuickJS 1.19 G cycles, parse included).
* The two costs to remove are in the Wasm top level (`variablemap_get` is 78% of the Wasm cycles: 0.48 G of the visit)
  and in compiling inline scripts (0.69 G). GC, host crossings, linking and the runtime's load are each 1-4%.
* The first visit (runtime cached, none of the page's scripts): 51 s wall, **1,845 MiB peak RSS**, 304 G instructions,
  216 G cycles; it is background work in Bowser's design (`docs/large-scripts.md`: about 15 s and 1.0 GiB for `base.js`
  in the compiler on an idle host, 19-22 s and 0.8 GiB in Wasmtime here).


## Memory, start-up and compile cost on this build

* **Resident memory of a cached visit.** An empty script: 21 MiB (QuickJS 3.3, Hermes 4.3, V8 jitless 42), against 40 MiB
  on the baseline. Typical workloads 23-47 MiB against 3-15 for QuickJS (geometric mean 5.2x QuickJS, 4.1x Hermes, 0.8x V8
  jitless, over all workloads: Offscript is now below V8 jitless). Allocation-heavy or large programs still cost a lot:
  `zoo-splay` 688 MiB (QuickJS 153), `octane-typescript` 442 MiB (98), `tooling-babel-parser` 288 MiB (101), `octane-zlib` 863 MiB
  (6), whose Emscripten code goes through run-time `eval`. These are cached visits; the baseline's figures, taken in the
  process that also compiled the unit, are not comparable.
* **Cold start of a unit** (compile with the runtime cached, then Wasmtime's compile of the unit with no cached native code,
  median of three; the table is `bench.py report` in the appendix). Selected rows, the baseline in brackets; `hermesc`
  compiles the same scripts in the last column:

| workload | script | Offscript compile | peak MiB | Wasmtime compile | peak MiB | native code | `hermesc` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `floor-empty` | 2 KB | 0.1 s (0.1) | 63 | 0.01 s | 19 | 0.1 MB | 0.002 s, 4 MiB |
| `octane-pdfjs` | 1.4 MB | 1.3 s (13.3) | 197 | 1.7 s (12.0) | 91 | 6.9 MB (20.3) | 2.8 s, 91 MiB |
| `tooling-babel-parser` | 790 KB | 1.1 s (1.3) | 161 | 1.1 s (1.7) | 86 | 4.9 MB (6.2) | n/a |
| `octane-typescript` | 2.5 MB | 1.5 s (2.4) | 246 | 3.0 s (3.6) | 134 | 10.1 MB (12.3) | 0.6 s, 49 MiB |
| `tooling-prettier` | 682 KB | 2.5 s (3.3) | 299 | 4.7 s (5.1) | 168 | 11.5 MB (14.8) | n/a |
| `octane-mandreel` | 4.9 MB | 21.8 s (17.0) | 742 | 7.1 s (11.0) | 379 | 38.0 MB (44.3) | 4.2 s, 465 MiB |
| `page-youtube-base` (`base.js`) | 2.6 MB | 17.0 s (22.4) | 824 | 22.2 s (28.5) | 790 | 62.9 MB (92.5) | n/a |
| `page-youtube-all` | 3.6 MB | 17.2 s (23.4) | 834 | 19.3 s (31.9) | 808 | 65.9 MB (95.4) | n/a |
| `tooling-typescript-transpile` (the 9 MB TypeScript compiler) | 8.9 MB | 24.2 s (34.9) | 926 | 64.5 s (99.2) | 3,505 | 87.4 MB (112.2) | n/a |

  CPU seconds are noisy on this host (SMT neighbours); the compile instruction counts are exact: -70% for `octane-pdfjs`,
  -25% for the YouTube scripts, -16% to -34% for the tooling workloads, -3% for `octane-mandreel`, +7% for the empty script.
  Hermes bytecode is 0.9-1.6x the script's size; Offscript's native code is 3x (pdf.js) to 25x (the YouTube scripts) as
  large, 87 MB for the TypeScript compiler.
* **Compile floor.** Every script still costs about 60 ms and 58-63 MiB to compile (`hermesc`: 2 ms, 4 MiB), 30-40x
  `hermesc` for scripts under 100 KB, because the runtime's view is forked and every pass runs for each unit.
* **Dynamic code.** `octane-code-load` (200 indirect evals of two cache-busted sources, 2 each iteration) runs 1.2-1.5 s
  per iteration against 8-14 ms for QuickJS (100-150x), retaining about 3 MiB per iteration, and fails before 200 iterations with
  "Dynamic compilation of this source is not supported". `tooling-uglify` spends 2.5 s at start-up on its 193 `new Function`
  calls (about 13 ms each).


## Correctness gaps still open on this build

`bench/repros/` has a script for each (`README.md` there lists the status at 3662c9d and at 4c95a3f8; nothing relevant has
changed since):

* **Legacy octal escapes** in sloppy-script string literals (`"\034"`) are rejected at compile time, so `octane-earley-boyer`
  (80 of them) does not compile. `bench/repros/legacy-octal-escapes.js`.
* **Repeated cache-busted `eval`s** (`octane-code-load`) fail after more than 80 iterations with "Dynamic compilation of this
  source is not supported" (the guard for names that a map interned locally); evaluating jQuery before the Closure Library
  is refused at once. `bench/repros/make-code-load-repro.py` writes the second.
* Fixed since the baseline: RegExp match results are iterable, `Proxy` trap keys are right, jQuery after Closure evaluates;
  `app-proxy`, terser, prettier and the TypeScript compiler now produce QuickJS's digests.


## Largest losses, by metric

Generated by `scripts/bench.py rank`: Offscript over the best of QuickJS, Hermes and V8 jitless on each workload.

### Execution instructions per iteration (primary): Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 399.98x | micro-array-queue | 0.78 G | V8 jitless | 9.06x | 2.87x | 399.98x |
| 94.69x | micro-array-callbacks | 2.07 G | V8 jitless | 47.05x | 22.70x | 94.69x |
| 73.76x | tooling-marked | 32.78 G | V8 jitless | 1.22x | - | 73.76x |
| 51.21x | app-proxy | 15.19 G | V8 jitless | 16.29x | 11.91x | 51.21x |
| 34.65x | micro-arrays | 1.27 G | V8 jitless | 17.98x | 13.35x | 34.65x |
| 27.54x | tooling-postcss | 26.55 G | V8 jitless | 12.27x | - | 27.54x |
| 25.20x | micro-array-push | 0.33 G | V8 jitless | 12.90x | 7.37x | 25.20x |
| 24.92x | tooling-typescript-transpile | 24.84 G | V8 jitless | 12.68x | - | 24.92x |
| 16.73x | app-functional | 4.18 G | V8 jitless | 5.88x | 7.99x | 16.73x |
| 15.31x | tooling-prettier | 45.96 G | V8 jitless | 6.41x | - | 15.31x |
| 15.18x | app-objects | 2.88 G | V8 jitless | 6.39x | 8.39x | 15.18x |
| 14.07x | octane-regexp | 5.74 G | V8 jitless | 1.70x | 3.02x | 14.07x |

### Execution cycles per iteration: Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 265.44x | micro-array-queue | 0.24 G | V8 jitless | 7.27x | 2.31x | 265.44x |
| 82.94x | micro-array-callbacks | 0.66 G | V8 jitless | 35.85x | 18.99x | 82.94x |
| 32.82x | app-proxy | 5.01 G | V8 jitless | 12.22x | 9.41x | 32.82x |
| 29.47x | tooling-marked | 8.68 G | V8 jitless | 1.00x | - | 29.47x |
| 26.42x | micro-arrays | 0.37 G | V8 jitless | 11.53x | 9.62x | 26.42x |
| 24.24x | micro-array-push | 0.12 G | V8 jitless | 12.02x | 7.26x | 24.24x |
| 14.43x | tooling-postcss | 7.73 G | V8 jitless | 5.70x | - | 14.43x |
| 12.47x | app-objects | 1.15 G | V8 jitless | 5.17x | 7.43x | 12.47x |
| 11.52x | octane-regexp | 2.29 G | V8 jitless | 1.69x | 2.68x | 11.52x |
| 11.47x | app-functional | 1.46 G | V8 jitless | 4.04x | 5.88x | 11.47x |
| 10.82x | micro-strings | 0.15 G | V8 jitless | 4.12x | 6.71x | 10.82x |
| 9.48x | app-classes | 0.57 G | V8 jitless | 4.88x | - | 9.48x |

### Execution wall time per iteration (loaded host): Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 255.55x | micro-array-queue | 50.8 ms | V8 jitless | 7.03x | 2.28x | 255.55x |
| 75.07x | micro-array-callbacks | 139.9 ms | V8 jitless | 36.27x | 16.39x | 75.07x |
| 29.33x | app-proxy | 1,097.7 ms | V8 jitless | 12.30x | 8.79x | 29.33x |
| 26.70x | tooling-marked | 1,810.0 ms | V8 jitless | 0.97x | - | 26.70x |
| 25.80x | micro-arrays | 77.9 ms | V8 jitless | 10.94x | 9.38x | 25.80x |
| 22.79x | micro-array-push | 25.7 ms | V8 jitless | 8.82x | 6.78x | 22.79x |
| 13.64x | app-objects | 333.0 ms | V8 jitless | 6.62x | 8.82x | 13.64x |
| 13.33x | tooling-postcss | 1,649.8 ms | V8 jitless | 5.64x | - | 13.33x |
| 11.38x | octane-regexp | 472.6 ms | V8 jitless | 1.69x | 2.72x | 11.38x |
| 11.11x | app-functional | 309.8 ms | V8 jitless | 3.90x | 5.85x | 11.11x |
| 10.84x | micro-strings | 30.8 ms | V8 jitless | 4.26x | 6.84x | 10.84x |
| 9.71x | app-classes | 121.1 ms | V8 jitless | 5.14x | - | 9.71x |

### Peak RSS while executing: Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 139.15x | octane-zlib | 862.6 MiB | QJS | 139.15x | 42.80x | 18.56x |
| 14.53x | octane-gbemu | 171.0 MiB | QJS | 14.53x | 10.92x | 2.16x |
| 9.80x | octane-typescript | 441.8 MiB | Hermes | 4.50x | 9.80x | 3.36x |
| 9.68x | tooling-uglify | 159.8 MiB | Hermes | 6.20x | 9.68x | 2.23x |
| 8.31x | app-json | 182.8 MiB | Hermes | 6.47x | 8.31x | 1.13x |
| 7.15x | micro-strings | 23.6 MiB | QJS | 7.15x | 2.85x | 0.47x |
| 7.15x | micro-int-math | 23.1 MiB | QJS | 7.15x | 5.39x | 0.52x |
| 7.14x | micro-array-queue | 23.4 MiB | QJS | 7.14x | 2.91x | 0.53x |
| 6.98x | micro-calls | 23.2 MiB | QJS | 6.98x | - | 0.52x |
| 6.94x | micro-props | 22.8 MiB | QJS | 6.94x | 5.32x | 0.54x |
| 6.88x | micro-global-vars | 22.8 MiB | QJS | 6.88x | 5.33x | 0.54x |
| 6.85x | micro-arrays | 24.2 MiB | QJS | 6.85x | 2.92x | 0.48x |

### Ahead-of-time compile, largest first: Offscript (compile + Wasmtime compile of the unit) against hermesc

| ratio (time) | workload | Offscript compile s | + Wasmtime s | hermesc s | Offscript peak MiB | with Wasmtime | hermesc MiB | unit Wasm | native code | .hbc |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 7x | octane-mandreel | 21.81 | 28.92 | 4.190 | 742 | 742 | 465 | 10.78 MB | 37.98 MB | 11.54 MB |
| 8x | tooling-uglify | 1.51 | 6.07 | 0.716 | 265 | 265 | 46 | 1.66 MB | 9.74 MB | 0.73 MB |
| 7x | octane-typescript | 1.53 | 4.54 | 0.621 | 246 | 246 | 49 | 3.95 MB | 10.08 MB | 2.05 MB |
| 1x | octane-pdfjs | 1.33 | 3.01 | 2.829 | 197 | 197 | 91 | 2.59 MB | 6.86 MB | 2.33 MB |
| 22x | octane-gbemu | 0.79 | 2.37 | 0.107 | 134 | 134 | 20 | 0.81 MB | 3.16 MB | 0.43 MB |
| 10x | octane-box2d | 0.68 | 2.00 | 0.196 | 145 | 145 | 24 | 0.66 MB | 3.76 MB | 0.45 MB |
| 12x | tooling-acorn | 0.38 | 1.02 | 0.086 | 100 | 100 | 15 | 0.95 MB | 2.24 MB | 0.47 MB |
| 12x | tooling-esprima | 0.45 | 1.00 | 0.082 | 104 | 104 | 15 | 0.96 MB | 2.19 MB | 0.49 MB |
| 22x | octane-regexp | 0.37 | 0.73 | 0.034 | 82 | 82 | 9 | 0.41 MB | 1.04 MB | 0.16 MB |
| 20x | zoo-crypto | 0.24 | 0.52 | 0.026 | 73 | 73 | 7 | 0.17 MB | 0.73 MB | 0.07 MB |
| 18x | tooling-source-map | 0.21 | 0.44 | 0.025 | 72 | 72 | 8 | 0.41 MB | 0.89 MB | 0.19 MB |
| 24x | zoo-raytrace | 0.13 | 0.28 | 0.012 | 67 | 67 | 5 | 0.09 MB | 0.42 MB | 0.04 MB |



## Appendix A: change since the baseline, per workload

`scripts/bench.py compare bench/results/baseline.json bench/results/trunk-93595ce1.json` (negative is better; wall time is noisy; peak RSS: cached visit against compile in process; the cold peak RSS column compares the cold run, which includes the compile, with the baseline's figure):

| workload | instructions/iter | cycles/iter | wall/iter (noisy) | peak RSS | cold peak RSS vs old peak RSS | compile instructions | compiler peak | Wasmtime compile ms | native code bytes | cached start ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | -5.1% | +15.9% | +21.1% | -60.2% | -40.4% | -37.3% | -2.7% | -41.7% | -25.6% | -68.8% |
| app-classes | -2.7% | -13.6% | -16.1% | -56.6% | -26.4% | -11.7% | +5.6% | -43.3% | -21.7% | -40.2% |
| app-eventloop | -18.4% | -14.9% | -14.6% | -52.2% | -48.8% | -6.3% | +7.5% | -10.0% | -21.3% | -70.2% |
| app-functional | -5.9% | -12.9% | -17.1% | -43.7% | -44.2% | -10.0% | +6.1% | -26.6% | -24.3% | -55.7% |
| app-generators | -25.4% | -31.3% | -28.4% | -57.3% | -43.3% | -19.7% | +0.9% | -40.5% | -32.3% | -51.6% |
| app-json | -71.8% | -68.7% | -69.2% | +6.7% | -68.3% | -1.7% | +8.2% | -36.5% | -12.4% | -18.6% |
| app-mapset | -58.3% | -59.7% | -59.4% | -40.8% | -43.9% | -7.1% | +5.7% | -14.6% | -17.5% | -21.7% |
| app-number | -27.6% | -23.7% | -36.4% | -49.9% | -39.0% | +2.3% | +8.3% | -32.0% | -6.6% | -71.7% |
| app-objects | -7.0% | -6.2% | +13.6% | -36.4% | -46.5% | -7.0% | +7.5% | -72.8% | -16.1% | -65.7% |
| app-proxy | +14.8% | +16.6% | +0.2% | -46.2% | -41.5% | +6.6% | +8.7% | -62.9% | -18.4% | +60.6% |
| app-templating | -7.7% | -5.0% | -6.2% | -43.8% | -35.5% | -7.4% | +7.8% | -34.2% | -15.8% | +13.3% |
| app-text | -2.3% | +0.5% | +3.1% | -38.2% | -42.8% | -3.5% | +8.4% | -37.2% | -16.7% | -20.7% |
| app-typedarray | -13.9% | -16.6% | -10.2% | -36.4% | -31.7% | +3.4% | +9.3% | -33.1% | -7.6% | -31.7% |
| app-vdom | -5.9% | -7.0% | -24.2% | -48.4% | -47.1% | -8.1% | +6.6% | -60.0% | -18.0% | -79.3% |
| floor-empty | - | - | - | -48.0% | -30.7% | +7.5% | +7.0% | -39.8% | -8.3% | -71.4% |
| micro-array-callbacks | +18.3% | +22.4% | +6.7% | -44.6% | -29.1% | +4.6% | +9.1% | -52.3% | -12.5% | -80.1% |
| micro-array-push | -6.2% | -18.3% | -23.2% | -44.4% | -32.8% | +6.9% | +8.5% | -71.0% | -19.0% | -77.1% |
| micro-array-queue | -8.0% | -18.9% | -20.2% | -44.0% | -32.4% | +7.0% | +8.8% | -60.5% | -7.1% | -84.9% |
| micro-arrays | +7.9% | +0.9% | +5.1% | -46.2% | -36.9% | +9.6% | +6.0% | -37.0% | -10.9% | -68.0% |
| micro-calls | -15.2% | -9.9% | -11.0% | -46.8% | -33.9% | +4.3% | +6.0% | -32.8% | -17.3% | -78.2% |
| micro-global-vars | -43.7% | -50.5% | -49.3% | -45.5% | -32.3% | +5.2% | +8.3% | -25.3% | -17.8% | -69.7% |
| micro-int-math | -20.5% | -23.1% | -24.5% | -44.8% | -32.8% | +7.1% | +8.4% | -36.7% | -13.0% | -72.3% |
| micro-json-parse | -98.3% | -98.4% | -98.4% | -37.1% | -50.7% | +5.1% | +6.8% | -11.1% | -12.1% | -81.1% |
| micro-json-stringify | -90.3% | -95.3% | -95.3% | -46.7% | -43.2% | +5.5% | +9.3% | -27.0% | -7.1% | -63.2% |
| micro-props | -17.7% | -8.0% | -10.0% | -46.4% | -32.6% | +4.9% | +8.3% | -28.6% | -15.3% | -78.8% |
| micro-strings | -6.6% | -21.1% | -19.3% | -43.7% | -32.8% | +5.2% | +8.7% | -39.2% | -17.6% | -70.1% |
| octane-box2d | -15.6% | -28.9% | -25.2% | -69.5% | -43.6% | -5.1% | +5.3% | -7.4% | -19.6% | -67.1% |
| octane-gbemu | -0.1% | +8.0% | +2.1% | -5.5% | -50.6% | -15.4% | -8.1% | +18.0% | -24.8% | -20.9% |
| octane-mandreel | -1.6% | -59.3% | -10.4% | -49.4% | -0.3% | -3.4% | -8.5% | -35.3% | -14.3% | -2.6% |
| octane-pdfjs | -5.6% | -24.9% | -30.7% | -70.6% | -52.1% | -69.7% | -45.2% | -86.0% | -66.2% | -61.8% |
| octane-regexp | -1.5% | +5.5% | -2.9% | -48.4% | -13.5% | -4.3% | -1.7% | -4.5% | -7.2% | -5.8% |
| octane-typescript | -4.6% | -10.1% | -12.0% | -5.2% | -66.8% | -18.8% | -18.3% | -15.5% | -17.7% | -50.2% |
| octane-zlib | -2.6% | -15.7% | -16.2% | +42.1% | -94.8% | -35.0% | -0.0% | -2.4% | -7.1% | -65.2% |
| page-youtube-all | - | +613.9% | - | -93.9% | -38.1% | -24.6% | -26.9% | -39.4% | -31.0% | +1543.5% |
| page-youtube-base | - | - | - | -95.0% | -37.7% | -24.5% | -24.7% | -21.9% | -32.1% | -21.8% |
| tooling-acorn | -10.3% | -42.9% | -43.4% | -6.1% | -74.7% | -26.1% | -11.0% | -14.4% | -14.9% | -57.6% |
| tooling-babel-parser | -2.2% | +2.3% | +10.6% | -4.5% | -67.5% | -21.1% | -15.0% | -33.3% | -20.9% | -51.8% |
| tooling-csso | -14.9% | -48.0% | -48.7% | -4.5% | +11.8% | -21.4% | -4.3% | -32.4% | -23.9% | -50.1% |
| tooling-esprima | -3.3% | -35.2% | -38.1% | -16.1% | -79.5% | -22.3% | -5.3% | -19.8% | -16.7% | -65.6% |
| tooling-marked | -0.2% | -22.6% | -29.0% | -43.6% | -24.1% | -19.2% | +0.9% | -12.2% | -14.4% | -66.9% |
| tooling-postcss | -1.3% | -7.3% | -14.5% | -16.2% | -48.7% | -21.1% | -5.2% | -27.1% | -18.5% | -62.8% |
| tooling-source-map | -5.0% | -3.7% | -2.8% | -38.6% | -64.4% | -25.3% | -5.4% | -38.4% | -28.9% | -69.6% |
| tooling-uglify | -2.8% | -13.9% | -22.1% | -5.3% | -20.6% | -16.5% | -3.3% | -1.1% | -17.4% | -15.4% |
| zoo-crypto | -10.8% | -6.8% | +3.5% | -63.5% | -32.7% | -7.9% | +3.2% | -3.9% | -19.2% | -59.2% |
| zoo-deltablue | -0.9% | +4.4% | +6.8% | -51.9% | -29.9% | -8.2% | +3.6% | -20.3% | -26.0% | -69.0% |
| zoo-navier-stokes | -9.1% | -14.7% | -15.7% | -39.6% | -43.8% | -5.1% | +7.7% | -10.8% | -17.6% | -50.4% |
| zoo-raytrace | -6.5% | +1.0% | +4.0% | -58.4% | -34.6% | -5.6% | +3.2% | -6.3% | -19.2% | -69.9% |
| zoo-richards | -0.8% | +20.5% | +23.5% | -52.1% | -33.5% | -5.7% | +5.7% | -9.1% | -22.3% | +271.5% |
| zoo-splay | -20.2% | -14.7% | -3.4% | +24.7% | -67.8% | -5.0% | +5.7% | -0.7% | -20.1% | +27.0% |
| geomean | -23.3% | -25.8% | -29.0% | -45.8% | - | -10.7% | -0.0% | -33.2% | -19.4% | -52.4% |


## Appendix B: share of samples by family of runtime functions, per workload

Percent of each profile (`bench/results/profiles-93595ce1/`); the families are patterns on function names in `scripts/bench.py` (`FAMILIES`).

| workload | GC | name-keyed variable and  | property access | call dispatch | numbers | strings | RegExp | JSON, collections, array | compiled JavaScript (the | other runtime Wasm | host (Wasmtime runtime,  |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-classes | 8 | 44 | 22 | 15 | 6 | 2 | 0 | 0 | 1 | 2 | 0 |
| app-functional | 9 | 44 | 16 | 19 | 6 | 4 | 0 | 0 | 2 | 1 | 0 |
| app-vdom | 7 | 18 | 36 | 19 | 9 | 7 | 0 | 2 | 0 | 2 | 0 |
| octane-pdfjs | 7 | 32 | 24 | 11 | 16 | 6 | 0 | 2 | 0 | 3 | 0 |
| octane-typescript | 7 | 3 | 73 | 14 | 3 | 0 | 0 | 0 | 1 | 1 | 0 |
| tooling-acorn | 9 | 7 | 59 | 16 | 4 | 0 | 2 | 0 | 1 | 1 | 0 |
| tooling-babel-parser | 6 | 5 | 72 | 11 | 4 | 1 | 0 | 0 | 1 | 0 | 0 |
| tooling-csso | 6 | 19 | 44 | 18 | 4 | 4 | 0 | 1 | 1 | 3 | 0 |
| tooling-esprima | 10 | 3 | 48 | 26 | 7 | 3 | 0 | 1 | 2 | 2 | 0 |
| tooling-marked | 0 | 0 | 1 | 1 | 0 | 0 | 99 | 0 | 0 | 0 | 0 |
| tooling-postcss | 4 | 13 | 12 | 6 | 4 | 1 | 60 | 0 | 0 | 0 | 0 |
| tooling-prettier | 7 | 40 | 29 | 15 | 3 | 2 | 0 | 1 | 1 | 2 | 0 |
| tooling-source-map | 7 | 10 | 47 | 23 | 4 | 5 | 4 | 1 | 0 | 0 | 0 |
| tooling-terser | 4 | 29 | 36 | 13 | 6 | 2 | 0 | 1 | 1 | 9 | 0 |
| tooling-typescript-transpile | 2 | 77 | 9 | 8 | 4 | 0 | 0 | 0 | 0 | 0 | 0 |
| tooling-uglify | 4 | 4 | 41 | 15 | 9 | 1 | 0 | 1 | 1 | 17 | 7 |


## Appendix C: full tables

Generated by `scripts/bench.py report`. Wall-clock cells were taken on a loaded host; Offscript's RSS is a cached visit's; reference engines are the baseline's measurements.

Recorded 2026-10-30T20:27:14.412979+00:00 at 0f949a2f0f (agent/perf-bench), CPUs [15, 14], load average at start ['28.00', '30.29', '28.99'] and end ['34.44', '30.60', '28.76'].

#### Execution: user-space instructions per iteration (G; `perf stat -e instructions:u`, the primary metric)

Median of the runs of the N-iteration script minus the zero-iteration script, all threads, divided by the iterations. Instruction counts of Offscript, QuickJS and Hermes repeat to within 0.01% on this host whatever its load (V8's to within 3%: its helper threads).

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 0.77 | 0.43 | 0.085 | - | 1.79x | - | 8.98x |
| app-classes | 1.72 | 0.28 | 0.16 | - | 6.04x | - | 10.72x |
| app-eventloop | 1.70 | 0.89 | 0.26 | 0.39 | 1.90x | 4.33x | 6.53x |
| app-functional | 4.18 | 0.71 | 0.25 | 0.52 | 5.88x | 7.99x | 16.73x |
| app-generators | 3.42 | 0.67 | 0.45 | - | 5.11x | - | 7.55x |
| app-json | 6.79 | 1.39 | 0.65 | 0.89 | 4.87x | 7.64x | 10.37x |
| app-mapset | 3.50 | 1.31 | 0.28 | - | 2.67x | - | 12.65x |
| app-number | 3.34 | 1.07 | 0.63 | 0.66 | 3.12x | 5.08x | 5.33x |
| app-objects | 2.88 | 0.45 | 0.19 | 0.34 | 6.39x | 8.39x | 15.18x |
| app-proxy | 15.19 | 0.93 | 0.30 | 1.28 | 16.29x | 11.91x | 51.21x |
| app-templating | 1.97 | 0.55 | 0.20 | 0.43 | 3.60x | 4.55x | 9.84x |
| app-text | 3.63 | 1.58 | 0.60 | 1.05 | 2.30x | 3.44x | 6.10x |
| app-typedarray | 3.50 | 1.67 | 1.09 | 1.00 | 2.10x | 3.50x | 3.22x |
| app-vdom | 3.77 | 1.39 | 0.44 | 0.87 | 2.70x | 4.35x | 8.59x |
| floor-empty | - | - | - | - | - | - | - |
| micro-array-callbacks | 2.07 | 0.044 | 0.022 | 0.091 | 47.05x | 22.70x | 94.69x |
| micro-array-push | 0.33 | 0.025 | 0.013 | 0.045 | 12.90x | 7.37x | 25.20x |
| micro-array-queue | 0.78 | 0.086 | 0.002 | 0.27 | 9.06x | 2.87x | 399.98x |
| micro-arrays | 1.27 | 0.070 | 0.037 | 0.095 | 17.98x | 13.35x | 34.65x |
| micro-calls | 0.14 | 0.076 | 0.037 | - | 1.83x | - | 3.74x |
| micro-global-vars | 0.091 | 0.037 | 0.021 | 0.028 | 2.45x | 3.30x | 4.29x |
| micro-int-math | 0.091 | 0.050 | 0.030 | 0.026 | 1.80x | 3.51x | 3.00x |
| micro-json-parse | 0.078 | 0.088 | 0.029 | 0.079 | 0.89x | 1.00x | 2.68x |
| micro-json-stringify | 0.090 | 0.14 | 0.017 | 0.100 | 0.63x | 0.90x | 5.17x |
| micro-props | 0.15 | 0.063 | 0.038 | 0.049 | 2.32x | 3.00x | 3.80x |
| micro-strings | 0.45 | 0.089 | 0.036 | 0.056 | 5.06x | 8.01x | 12.47x |
| octane-box2d | 5.37 | 1.87 | 1.31 | 1.05 | 2.87x | 5.13x | 4.11x |
| octane-code-load | - | 0.095 | 0.030 | 0.13 | - | - | - |
| octane-earley-boyer | - | 1.65 | 0.60 | 1.10 | - | - | - |
| octane-gbemu | 30.19 | 6.88 | 4.32 | 4.43 | 4.39x | 6.81x | 6.99x |
| octane-mandreel | 92.73 | 38.11 | 19.25 | 16.32 | 2.43x | 5.68x | 4.82x |
| octane-pdfjs | 16.57 | 3.83 | 1.39 | 2.57 | 4.32x | 6.46x | 11.92x |
| octane-regexp | 5.74 | 3.37 | 0.41 | 1.90 | 1.70x | 3.02x | 14.07x |
| octane-typescript | 89.30 | 21.10 | 11.66 | 15.86 | 4.23x | 5.63x | 7.66x |
| octane-zlib | 366.06 | 168.40 | 92.31 | 114.95 | 2.17x | 3.18x | 3.97x |
| page-youtube-all | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - |
| tooling-acorn | 16.76 | 4.86 | 2.25 | 3.56 | 3.44x | 4.70x | 7.44x |
| tooling-babel-parser | 31.83 | 6.27 | 2.73 | - | 5.08x | - | 11.65x |
| tooling-csso | 25.93 | 7.24 | 3.57 | - | 3.58x | - | 7.27x |
| tooling-esprima | 18.23 | 7.51 | 3.58 | 4.89 | 2.43x | 3.73x | 5.09x |
| tooling-marked | 32.78 | 26.94 | 0.44 | - | 1.22x | - | 73.76x |
| tooling-postcss | 26.55 | 2.16 | 0.96 | - | 12.27x | - | 27.54x |
| tooling-prettier | 45.96 | 7.17 | 3.00 | - | 6.41x | - | 15.31x |
| tooling-source-map | 19.44 | 7.12 | 2.96 | 4.24 | 2.73x | 4.58x | 6.57x |
| tooling-terser | 29.15 | 5.23 | 2.35 | - | 5.57x | - | 12.39x |
| tooling-typescript-transpile | 24.84 | 1.96 | 1.00 | - | 12.68x | - | 24.92x |
| tooling-uglify | 34.78 | 8.67 | 3.93 | 6.32 | 4.01x | 5.50x | 8.84x |
| zoo-crypto | 2.92 | 2.47 | 1.29 | 0.90 | 1.18x | 3.25x | 2.27x |
| zoo-deltablue | 0.23 | 0.096 | 0.053 | 0.073 | 2.44x | 3.21x | 4.44x |
| zoo-navier-stokes | 1.18 | 1.28 | 1.17 | 0.93 | 0.93x | 1.27x | 1.01x |
| zoo-raytrace | 0.85 | 0.55 | 0.21 | 0.45 | 1.53x | 1.90x | 4.06x |
| zoo-richards | 0.11 | 0.055 | 0.030 | 0.032 | 2.08x | 3.55x | 3.84x |
| zoo-splay | 0.038 | 0.024 | 0.018 | 0.025 | 1.61x | 1.52x | 2.17x |

#### Execution: user-space cycles per iteration (G; `perf stat -e cycles:u`, the second metric)

Counts the time a core spends on the process, not time spent waiting for a core, so it is less sensitive to load than wall time, but SMT siblings and memory contention still move it by 10-30%.

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 0.29 | 0.16 | 0.033 | - | 1.83x | - | 8.96x |
| app-classes | 0.57 | 0.12 | 0.060 | - | 4.88x | - | 9.48x |
| app-eventloop | 0.64 | 0.44 | 0.14 | 0.14 | 1.46x | 4.51x | 4.55x |
| app-functional | 1.46 | 0.36 | 0.13 | 0.25 | 4.04x | 5.88x | 11.47x |
| app-generators | 1.29 | 0.29 | 0.18 | - | 4.42x | - | 6.97x |
| app-json | 2.75 | 0.69 | 0.38 | 0.43 | 4.01x | 6.46x | 7.32x |
| app-mapset | 1.20 | 0.63 | 0.14 | - | 1.90x | - | 8.29x |
| app-number | 1.28 | 0.57 | 0.26 | 0.31 | 2.23x | 4.18x | 4.97x |
| app-objects | 1.15 | 0.22 | 0.092 | 0.15 | 5.17x | 7.43x | 12.47x |
| app-proxy | 5.01 | 0.41 | 0.15 | 0.53 | 12.22x | 9.41x | 32.82x |
| app-templating | 0.89 | 0.28 | 0.12 | 0.25 | 3.17x | 3.58x | 7.08x |
| app-text | 1.47 | 0.68 | 0.28 | 0.44 | 2.17x | 3.38x | 5.26x |
| app-typedarray | 1.16 | 0.80 | 0.39 | 0.40 | 1.45x | 2.90x | 2.99x |
| app-vdom | 1.70 | 0.84 | 0.23 | 0.43 | 2.02x | 3.99x | 7.37x |
| floor-empty | - | - | - | - | - | - | - |
| micro-array-callbacks | 0.66 | 0.018 | 0.008 | 0.035 | 35.85x | 18.99x | 82.94x |
| micro-array-push | 0.12 | 0.010 | 0.005 | 0.017 | 12.02x | 7.26x | 24.24x |
| micro-array-queue | 0.24 | 0.033 | 0.001 | 0.10 | 7.27x | 2.31x | 265.44x |
| micro-arrays | 0.37 | 0.032 | 0.014 | 0.038 | 11.53x | 9.62x | 26.42x |
| micro-calls | 0.052 | 0.032 | 0.014 | - | 1.60x | - | 3.64x |
| micro-global-vars | 0.028 | 0.017 | 0.008 | 0.011 | 1.68x | 2.62x | 3.66x |
| micro-int-math | 0.045 | 0.029 | 0.012 | 0.018 | 1.56x | 2.60x | 3.75x |
| micro-json-parse | 0.025 | 0.043 | 0.015 | 0.039 | 0.59x | 0.64x | 1.69x |
| micro-json-stringify | 0.018 | 0.065 | 0.008 | 0.045 | 0.28x | 0.41x | 2.21x |
| micro-props | 0.052 | 0.028 | 0.014 | 0.019 | 1.87x | 2.76x | 3.65x |
| micro-strings | 0.15 | 0.035 | 0.014 | 0.022 | 4.12x | 6.71x | 10.82x |
| octane-box2d | 1.81 | 0.99 | 0.62 | 0.51 | 1.83x | 3.56x | 2.90x |
| octane-code-load | - | 0.061 | 0.023 | 0.11 | - | - | - |
| octane-earley-boyer | - | 0.87 | 0.25 | 0.48 | - | - | - |
| octane-gbemu | 8.64 | 3.08 | 1.67 | 1.82 | 2.81x | 4.75x | 5.17x |
| octane-mandreel | 29.17 | 20.44 | 7.63 | 7.10 | 1.43x | 4.11x | 3.83x |
| octane-pdfjs | 4.44 | 1.77 | 0.59 | 1.06 | 2.51x | 4.19x | 7.59x |
| octane-regexp | 2.29 | 1.35 | 0.20 | 0.85 | 1.69x | 2.68x | 11.52x |
| octane-typescript | 32.99 | 13.66 | 6.44 | 8.29 | 2.42x | 3.98x | 5.12x |
| octane-zlib | 124.84 | 99.49 | 33.74 | 50.23 | 1.25x | 2.49x | 3.70x |
| page-youtube-all | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - |
| tooling-acorn | 3.96 | 3.32 | 1.22 | 1.78 | 1.19x | 2.23x | 3.23x |
| tooling-babel-parser | 10.33 | 3.53 | 1.35 | - | 2.92x | - | 7.62x |
| tooling-csso | 6.83 | 4.74 | 1.99 | - | 1.44x | - | 3.43x |
| tooling-esprima | 5.19 | 4.44 | 1.79 | 2.27 | 1.17x | 2.28x | 2.91x |
| tooling-marked | 8.68 | 8.68 | 0.29 | - | 1.00x | - | 29.47x |
| tooling-postcss | 7.73 | 1.36 | 0.54 | - | 5.70x | - | 14.43x |
| tooling-prettier | 16.54 | 4.35 | 1.77 | - | 3.80x | - | 9.35x |
| tooling-source-map | 7.60 | 3.37 | 1.35 | 1.93 | 2.26x | 3.94x | 5.64x |
| tooling-terser | 6.54 | 3.09 | 1.33 | - | 2.12x | - | 4.90x |
| tooling-typescript-transpile | 6.38 | 1.30 | 0.71 | - | 4.90x | - | 9.04x |
| tooling-uglify | 13.34 | 5.94 | 2.58 | 3.46 | 2.25x | 3.85x | 5.17x |
| zoo-crypto | 1.07 | 1.23 | 0.45 | 0.38 | 0.87x | 2.83x | 2.39x |
| zoo-deltablue | 0.080 | 0.044 | 0.021 | 0.027 | 1.82x | 2.99x | 3.85x |
| zoo-navier-stokes | 0.34 | 0.56 | 0.42 | 0.37 | 0.61x | 0.92x | 0.81x |
| zoo-raytrace | 0.32 | 0.27 | 0.091 | 0.19 | 1.17x | 1.68x | 3.48x |
| zoo-richards | 0.038 | 0.024 | 0.011 | 0.012 | 1.60x | 3.18x | 3.45x |
| zoo-splay | 0.023 | 0.016 | 0.012 | 0.016 | 1.46x | 1.44x | 1.88x |

#### Execution: wall time per iteration (ms; median (minimum) ±half the relative range; LOADED HOST)

**Taken on a loaded host** (load average 20-40 on 32 CPUs from other builds and a game): treat it as indicative; the instruction and cycle tables above are the scoreboard. Measured inside the script, five runs per engine interleaved on one pinned core (three for slow Offscript units).

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 63.5 (60.6) ±6% | 32.5 (29.9) ±18% | 7.1 (5.5) ±23% | - | 1.95x | - | 8.99x |
| app-classes | 121 (112) ±10% | 23.5 (21.4) ±14% | 12.5 (10.7) ±16% | - | 5.14x | - | 9.71x |
| app-eventloop | 136 (120) ±13% | 92.7 (72.6) ±14% | 29.9 (23.7) ±11% | 30.6 (27.3) ±28% | 1.47x | 4.44x | 4.56x |
| app-functional | 310 (241) ±14% | 79.4 (69.3) ±11% | 27.9 (18.6) ±21% | 53.0 (35.9) ±19% | 3.90x | 5.85x | 11.11x |
| app-generators | 274 (244) ±13% | 59.6 (54.1) ±11% | 37.9 (36.4) ±6% | - | 4.60x | - | 7.24x |
| app-json | 589 (553) ±5% | 154 (113) ±18% | 91.6 (71.3) ±21% | 99.0 (65.5) ±26% | 3.83x | 5.94x | 6.43x |
| app-mapset | 258 (217) ±10% | 148 (128) ±25% | 40.2 (29.8) ±31% | - | 1.74x | - | 6.42x |
| app-number | 272 (252) ±5% | 136 (109) ±17% | 55.7 (54.6) ±33% | 73.9 (61.6) ±27% | 2.00x | 3.68x | 4.89x |
| app-objects | 333 (239) ±25% | 50.3 (46.0) ±14% | 24.4 (19.9) ±29% | 37.8 (32.8) ±20% | 6.62x | 8.82x | 13.64x |
| app-proxy | 1,098 (1,058) ±12% | 89.3 (83.2) ±13% | 37.4 (33.7) ±19% | 125 (116) ±11% | 12.30x | 8.79x | 29.33x |
| app-templating | 189 (170) ±19% | 66.1 (55.8) ±16% | 27.9 (25.9) ±24% | 54.5 (52.4) ±5% | 2.86x | 3.47x | 6.80x |
| app-text | 322 (306) ±6% | 162 (137) ±10% | 61.2 (58.0) ±12% | 92.8 (88.3) ±10% | 1.99x | 3.48x | 5.26x |
| app-typedarray | 262 (251) ±13% | 176 (166) ±7% | 90.1 (79.1) ±17% | 84.5 (80.3) ±11% | 1.48x | 3.10x | 2.90x |
| app-vdom | 369 (368) ±2% | 224 (190) ±11% | 59.8 (45.6) ±25% | 99.9 (89.6) ±12% | 1.65x | 3.69x | 6.16x |
| floor-empty | - | - | - | - | - | - | - |
| micro-array-callbacks | 140 (123) ±8% | 3.9 (3.7) ±22% | 1.9 (1.7) ±9% | 8.5 (7.2) ±26% | 36.27x | 16.39x | 75.07x |
| micro-array-push | 25.7 (22.5) ±14% | 2.9 (2.2) ±46% | 1.1 (1.1) ±2% | 3.8 (3.6) ±14% | 8.82x | 6.78x | 22.79x |
| micro-array-queue | 50.8 (43.7) ±12% | 7.2 (7.1) ±33% | 0.2 (0.2) ±6% | 22.2 (21.5) ±4% | 7.03x | 2.28x | 255.55x |
| micro-arrays | 77.9 (56.7) ±17% | 7.1 (7.0) ±2% | 3.0 (3.0) ±7% | 8.3 (7.5) ±5% | 10.94x | 9.38x | 25.80x |
| micro-calls | 10.9 (9.8) ±11% | 6.7 (6.6) ±3% | 3.0 (2.9) ±3% | - | 1.63x | - | 3.65x |
| micro-global-vars | 5.9 (4.5) ±23% | 3.5 (3.4) ±6% | 1.6 (1.5) ±11% | 2.2 (2.2) ±4% | 1.67x | 2.65x | 3.73x |
| micro-int-math | 9.7 (8.7) ±8% | 6.3 (6.3) ±0% | 2.6 (2.6) ±1% | 3.8 (3.7) ±4% | 1.54x | 2.53x | 3.72x |
| micro-json-parse | 5.7 (3.5) ±22% | 10.4 (10.1) ±4% | 3.3 (3.2) ±7% | 8.4 (8.3) ±2% | 0.54x | 0.67x | 1.69x |
| micro-json-stringify | 4.0 (3.9) ±42% | 14.3 (12.9) ±9% | 2.2 (2.0) ±9% | 10.5 (9.5) ±10% | 0.28x | 0.38x | 1.81x |
| micro-props | 10.9 (9.9) ±7% | 5.9 (5.9) ±1% | 3.0 (2.8) ±4% | 4.0 (3.4) ±11% | 1.85x | 2.70x | 3.58x |
| micro-strings | 30.8 (20.2) ±24% | 7.2 (6.2) ±12% | 2.8 (2.6) ±4% | 4.5 (3.6) ±11% | 4.26x | 6.84x | 10.84x |
| octane-box2d | 382 (286) ±17% | 222 (166) ±14% | 143 (121) ±13% | 110 (99.9) ±17% | 1.72x | 3.47x | 2.67x |
| octane-code-load | - | 13.9 (12.9) ±8% | 5.1 (5.0) ±3% | 23.6 (23.4) ±11% | - | - | - |
| octane-earley-boyer | - | 186 (184) ±11% | 60.3 (54.6) ±12% | 112 (90.2) ±15% | - | - | - |
| octane-gbemu | 1,851 (1,585) ±8% | 653 (606) ±7% | 360 (257) ±16% | 386 (296) ±12% | 2.83x | 4.79x | 5.15x |
| octane-mandreel | 6,330 (4,752) ±14% | 4,064 (3,922) ±8% | 1,614 (1,456) ±19% | 1,381 (1,271) ±60% | 1.56x | 4.58x | 3.92x |
| octane-pdfjs | 910 (728) ±22% | 371 (334) ±7% | 126 (116) ±7% | 223 (208) ±5% | 2.45x | 4.08x | 7.23x |
| octane-regexp | 473 (443) ±3% | 279 (237) ±18% | 41.5 (37.0) ±6% | 174 (172) ±25% | 1.69x | 2.72x | 11.38x |
| octane-typescript | 7,116 (6,424) ±8% | 2,727 (2,541) ±5% | 1,418 (1,311) ±5% | 1,772 (1,767) ±1% | 2.61x | 4.02x | 5.02x |
| octane-zlib | 27,188 (22,234) ±14% | 21,479 (20,479) ±4% | 7,224 (6,834) ±9% | 10,794 (10,058) ±7% | 1.27x | 2.52x | 3.76x |
| page-youtube-all | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - |
| tooling-acorn | 726 (708) ±8% | 622 (474) ±19% | 252 (242) ±7% | 347 (242) ±17% | 1.17x | 2.09x | 2.88x |
| tooling-babel-parser | 1,893 (1,463) ±20% | 610 (564) ±12% | 262 (254) ±3% | - | 3.10x | - | 7.24x |
| tooling-csso | 1,429 (1,411) ±25% | 989 (869) ±12% | 444 (370) ±11% | - | 1.45x | - | 3.21x |
| tooling-esprima | 852 (789) ±33% | 842 (755) ±25% | 351 (273) ±16% | 424 (380) ±12% | 1.01x | 2.01x | 2.43x |
| tooling-marked | 1,810 (1,620) ±28% | 1,866 (1,594) ±12% | 67.8 (65.2) ±57% | - | 0.97x | - | 26.70x |
| tooling-postcss | 1,650 (1,479) ±13% | 292 (271) ±44% | 124 (116) ±9% | - | 5.64x | - | 13.33x |
| tooling-prettier | 3,440 (2,488) ±16% | 900 (881) ±3% | 371 (366) ±3% | - | 3.82x | - | 9.27x |
| tooling-source-map | 1,660 (1,565) ±18% | 693 (673) ±33% | 300 (293) ±14% | 416 (394) ±8% | 2.39x | 3.99x | 5.53x |
| tooling-terser | 1,364 (1,350) ±1% | 622 (533) ±12% | 278 (263) ±7% | - | 2.19x | - | 4.90x |
| tooling-typescript-transpile | 1,352 (1,249) ±16% | 274 (271) ±6% | 152 (135) ±8% | - | 4.93x | - | 8.89x |
| tooling-uglify | 2,612 (2,391) ±16% | 1,235 (1,218) ±3% | 560 (493) ±6% | 735 (583) ±11% | 2.12x | 3.55x | 4.66x |
| zoo-crypto | 248 (229) ±7% | 272 (250) ±6% | 104 (98.3) ±11% | 85.2 (78.0) ±23% | 0.91x | 2.92x | 2.38x |
| zoo-deltablue | 18.2 (16.9) ±9% | 9.6 (8.5) ±13% | 4.5 (4.3) ±5% | 5.9 (5.0) ±11% | 1.90x | 3.09x | 4.02x |
| zoo-navier-stokes | 73.7 (61.6) ±13% | 122 (120) ±6% | 97.1 (91.7) ±10% | 85.3 (82.0) ±10% | 0.60x | 0.86x | 0.76x |
| zoo-raytrace | 68.2 (61.8) ±8% | 60.1 (56.2) ±18% | 19.8 (18.7) ±10% | 41.8 (36.1) ±8% | 1.13x | 1.63x | 3.45x |
| zoo-richards | 8.7 (7.3) ±86% | 5.3 (4.9) ±6% | 2.4 (2.3) ±4% | 2.6 (2.5) ±7% | 1.63x | 3.33x | 3.56x |
| zoo-splay | 5.8 (5.4) ±7% | 3.6 (3.4) ±6% | 2.8 (2.4) ±10% | 3.5 (3.4) ±3% | 1.61x | 1.65x | 2.11x |

#### First iteration (ms, cold; median; LOADED HOST)

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 74.0 | 33.8 | 13.5 | - | 2.19x | - | 5.50x |
| app-classes | 138 | 28.1 | 17.8 | - | 4.91x | - | 7.73x |
| app-eventloop | 160 | 103 | 35.1 | 43.0 | 1.55x | 3.72x | 4.56x |
| app-functional | 334 | 87.7 | 38.1 | 58.0 | 3.81x | 5.76x | 8.76x |
| app-generators | 291 | 68.8 | 45.2 | - | 4.23x | - | 6.43x |
| app-json | 698 | 171 | 117 | 99.0 | 4.07x | 7.05x | 5.96x |
| app-mapset | 275 | 193 | 40.2 | - | 1.43x | - | 6.84x |
| app-number | 280 | 118 | 59.7 | 66.0 | 2.38x | 4.24x | 4.69x |
| app-objects | 270 | 57.8 | 32.4 | 58.0 | 4.67x | 4.66x | 8.33x |
| app-proxy | 1,133 | 95.9 | 38.6 | 141 | 11.82x | 8.04x | 29.32x |
| app-templating | 183 | 62.9 | 37.9 | 66.0 | 2.91x | 2.77x | 4.83x |
| app-text | 333 | 147 | 66.8 | 97.0 | 2.26x | 3.43x | 4.98x |
| app-typedarray | 261 | 170 | 83.3 | 84.0 | 1.54x | 3.11x | 3.13x |
| app-vdom | 378 | 217 | 70.1 | 106 | 1.74x | 3.57x | 5.39x |
| floor-empty | - | - | - | - | - | - | - |
| micro-array-callbacks | 146 | 4.1 | 1.8 | 8.0 | 35.51x | 18.25x | 78.98x |
| micro-array-push | 31.0 | 2.3 | 1.4 | 4.0 | 13.45x | 7.75x | 21.82x |
| micro-array-queue | 56.0 | 7.5 | 0.3 | 22.0 | 7.43x | 2.55x | 221.35x |
| micro-arrays | 101 | 7.5 | 4.5 | 8.0 | 13.51x | 12.62x | 22.57x |
| micro-calls | 13.0 | 6.5 | 4.1 | - | 2.00x | - | 3.14x |
| micro-global-vars | 8.0 | 3.5 | 1.6 | 2.0 | 2.29x | 4.00x | 4.93x |
| micro-int-math | 12.0 | 6.4 | 4.2 | 4.0 | 1.88x | 3.00x | 2.87x |
| micro-json-parse | 7.0 | 12.2 | 3.8 | 11.0 | 0.57x | 0.64x | 1.83x |
| micro-json-stringify | 4.0 | 15.2 | 3.5 | 12.0 | 0.26x | 0.33x | 1.13x |
| micro-props | 12.0 | 5.9 | 3.0 | 4.0 | 2.05x | 3.00x | 3.97x |
| micro-strings | 22.0 | 7.7 | 3.7 | 5.0 | 2.85x | 4.40x | 5.87x |
| octane-box2d | 476 | 218 | 161 | 115 | 2.19x | 4.14x | 2.96x |
| octane-code-load | - | 13.3 | 6.7 | 23.0 | - | - | - |
| octane-earley-boyer | - | 202 | 65.7 | 111 | - | - | - |
| octane-gbemu | 2,273 | 827 | 442 | 446 | 2.75x | 5.10x | 5.14x |
| octane-mandreel | 6,330 | 4,064 | 1,614 | 1,381 | 1.56x | 4.58x | 3.92x |
| octane-pdfjs | 732 | 374 | 134 | 230 | 1.96x | 3.18x | 5.47x |
| octane-regexp | 512 | 272 | 41.3 | 172 | 1.88x | 2.98x | 12.41x |
| octane-typescript | 7,116 | 2,727 | 1,418 | 1,772 | 2.61x | 4.02x | 5.02x |
| octane-zlib | 27,188 | 21,479 | 7,224 | 10,794 | 1.27x | 2.52x | 3.76x |
| page-youtube-all | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - |
| tooling-acorn | 790 | 660 | 253 | 346 | 1.20x | 2.28x | 3.12x |
| tooling-babel-parser | 2,042 | 626 | 248 | - | 3.26x | - | 8.25x |
| tooling-csso | 1,455 | 970 | 444 | - | 1.50x | - | 3.28x |
| tooling-esprima | 1,006 | 807 | 362 | 454 | 1.25x | 2.22x | 2.78x |
| tooling-marked | 1,941 | 1,966 | 97.5 | - | 0.99x | - | 19.91x |
| tooling-postcss | 1,741 | 269 | 135 | - | 6.48x | - | 12.88x |
| tooling-prettier | 3,509 | 874 | 403 | - | 4.01x | - | 8.70x |
| tooling-source-map | 1,689 | 736 | 300 | 421 | 2.29x | 4.01x | 5.62x |
| tooling-terser | 1,378 | 625 | 326 | - | 2.20x | - | 4.22x |
| tooling-typescript-transpile | 1,745 | 267 | 195 | - | 6.53x | - | 8.94x |
| tooling-uglify | 2,612 | 1,235 | 560 | 735 | 2.12x | 3.55x | 4.66x |
| zoo-crypto | 233 | 266 | 103 | 90.0 | 0.87x | 2.59x | 2.26x |
| zoo-deltablue | 18.0 | 9.9 | 5.6 | 6.0 | 1.81x | 3.00x | 3.23x |
| zoo-navier-stokes | 91.0 | 126 | 101 | 88.0 | 0.72x | 1.03x | 0.90x |
| zoo-raytrace | 67.0 | 58.9 | 23.1 | 47.0 | 1.14x | 1.43x | 2.90x |
| zoo-richards | 9.0 | 5.2 | 2.8 | 3.0 | 1.73x | 3.00x | 3.16x |
| zoo-splay | 3.0 | 3.9 | 1.6 | 5.0 | 0.76x | 0.60x | 1.86x |

#### Peak RSS of the whole process while executing (MiB)

Offscript includes Wasmtime compiling the unit in the same process (the CLI has no native-code cache for units) and the loaded runtime; the compile table gives the run-phase peak without the compile.

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 28 | 8 | 60 | - | 3.59x | - | 0.47x |
| app-classes | 30 | 5 | 62 | - | 5.69x | - | 0.49x |
| app-eventloop | 30 | 8 | 64 | 15 | 3.98x | 2.06x | 0.47x |
| app-functional | 47 | 10 | 116 | 14 | 4.49x | 3.48x | 0.41x |
| app-generators | 36 | 6 | 81 | - | 6.52x | - | 0.45x |
| app-json | 183 | 28 | 162 | 22 | 6.47x | 8.31x | 1.13x |
| app-mapset | 47 | 15 | 83 | - | 3.17x | - | 0.57x |
| app-number | 26 | 4 | 57 | 9 | 6.81x | 2.83x | 0.45x |
| app-objects | 40 | 8 | 99 | 13 | 5.00x | 3.12x | 0.41x |
| app-proxy | 29 | 5 | 57 | 10 | 5.65x | 2.76x | 0.51x |
| app-templating | 34 | 7 | 121 | 16 | 4.63x | 2.13x | 0.28x |
| app-text | 39 | 8 | 85 | 14 | 4.98x | 2.80x | 0.46x |
| app-typedarray | 39 | 8 | 64 | 13 | 4.67x | 2.95x | 0.61x |
| app-vdom | 35 | 8 | 100 | 17 | 4.22x | 2.11x | 0.35x |
| floor-empty | 21 | 3 | 42 | 4 | 6.26x | 4.92x | 0.51x |
| micro-array-callbacks | 23 | 4 | 46 | 8 | 6.58x | 2.90x | 0.50x |
| micro-array-push | 23 | 4 | 46 | 8 | 6.53x | 2.80x | 0.50x |
| micro-array-queue | 23 | 3 | 44 | 8 | 7.14x | 2.91x | 0.53x |
| micro-arrays | 24 | 4 | 50 | 8 | 6.85x | 2.92x | 0.48x |
| micro-calls | 23 | 3 | 44 | - | 6.98x | - | 0.52x |
| micro-global-vars | 23 | 3 | 42 | 4 | 6.88x | 5.33x | 0.54x |
| micro-int-math | 23 | 3 | 44 | 4 | 7.15x | 5.39x | 0.52x |
| micro-json-parse | 46 | 9 | 52 | 15 | 4.95x | 3.13x | 0.87x |
| micro-json-stringify | 30 | 5 | 47 | 11 | 5.95x | 2.62x | 0.64x |
| micro-props | 23 | 3 | 42 | 4 | 6.94x | 5.32x | 0.54x |
| micro-strings | 24 | 3 | 51 | 8 | 7.15x | 2.85x | 0.47x |
| octane-box2d | 44 | 8 | 66 | 12 | 5.31x | 3.60x | 0.66x |
| octane-code-load | - | 14 | 148 | 42 | - | - | - |
| octane-earley-boyer | - | 16 | 79 | 17 | - | - | - |
| octane-gbemu | 171 | 12 | 79 | 16 | 14.53x | 10.92x | 2.16x |
| octane-mandreel | 250 | 63 | 94 | 43 | 3.93x | 5.84x | 2.67x |
| octane-pdfjs | 79 | 25 | 104 | 19 | 3.12x | 4.23x | 0.75x |
| octane-regexp | 42 | 7 | 50 | 12 | 6.19x | 3.48x | 0.83x |
| octane-typescript | 442 | 98 | 132 | 45 | 4.50x | 9.80x | 3.36x |
| octane-zlib | 863 | 6 | 46 | 20 | 139.15x | 42.80x | 18.56x |
| page-youtube-all | 80 | 37 | 84 | - | 2.16x | - | 0.95x |
| page-youtube-base | 64 | 34 | 77 | - | 1.87x | - | 0.83x |
| tooling-acorn | 249 | 111 | 169 | 38 | 2.25x | 6.58x | 1.47x |
| tooling-babel-parser | 288 | 101 | 156 | - | 2.84x | - | 1.85x |
| tooling-csso | 172 | 34 | 95 | - | 5.07x | - | 1.82x |
| tooling-esprima | 248 | 117 | 170 | 40 | 2.13x | 6.15x | 1.46x |
| tooling-marked | 39 | 8 | 52 | - | 4.89x | - | 0.76x |
| tooling-postcss | 95 | 26 | 128 | - | 3.66x | - | 0.75x |
| tooling-prettier | 102 | 23 | 90 | - | 4.37x | - | 1.13x |
| tooling-source-map | 69 | 21 | 108 | 21 | 3.27x | 3.25x | 0.64x |
| tooling-terser | 85 | 26 | 90 | - | 3.27x | - | 0.95x |
| tooling-typescript-transpile | 134 | 91 | 124 | - | 1.48x | - | 1.08x |
| tooling-uglify | 160 | 26 | 72 | 16 | 6.20x | 9.68x | 2.23x |
| zoo-crypto | 24 | 4 | 43 | 5 | 6.32x | 4.71x | 0.55x |
| zoo-deltablue | 24 | 4 | 46 | 10 | 6.33x | 2.42x | 0.52x |
| zoo-navier-stokes | 38 | 6 | 48 | 14 | 6.70x | 2.60x | 0.78x |
| zoo-raytrace | 24 | 4 | 46 | 10 | 6.66x | 2.28x | 0.51x |
| zoo-richards | 23 | 4 | 43 | 5 | 6.52x | 4.82x | 0.54x |
| zoo-splay | 688 | 153 | 347 | 118 | 4.51x | 5.83x | 1.99x |

#### Start-up to the end of the script above an empty script, no iterations (ms)

The script's top level plus setup(), measured from outside: process wall time for QuickJS, V8 and Hermes (the Hermes bytecode is precompiled; V8 and QuickJS parse), and for Offscript and QuickJS-Wasm the host's runtime load, instantiation and run phases with the unit's native code assumed cached (Wasmtime's compile of it excluded). The empty script's own cost is subtracted (next table).

| workload | Offscript | QJS | V8 jitless | Hermes | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 0.2 | -5.6 | -10.9 | - | -0.04x | - | -0.02x |
| app-classes | 17.9 | 4.6 | -0.9 | - | 3.92x | - | -20.43x |
| app-eventloop | -0.5 | -5.6 | -10.8 | -3.4 | 0.09x | 0.15x | 0.05x |
| app-functional | 23.9 | 19.8 | 4.2 | 6.7 | 1.21x | 3.58x | 5.69x |
| app-generators | 11.1 | 4.5 | -6.2 | - | 2.46x | - | -1.80x |
| app-json | 214 | 45.2 | 19.7 | 27.4 | 4.74x | 7.81x | 10.89x |
| app-mapset | 135 | 46.0 | 16.3 | - | 2.94x | - | 8.29x |
| app-number | -0.4 | -5.6 | -6.1 | -3.4 | 0.07x | 0.12x | 0.07x |
| app-objects | 2.5 | 6.4 | 40.5 | 9.1 | 0.39x | 0.27x | 0.06x |
| app-proxy | 29.2 | -2.2 | 33.1 | 4.6 | -13.03x | 6.31x | 0.88x |
| app-templating | 83.8 | 11.7 | 10.1 | 13.3 | 7.19x | 6.29x | 8.27x |
| app-text | 90.3 | 41.8 | 25.4 | 44.7 | 2.16x | 2.02x | 3.56x |
| app-typedarray | 144 | 182 | 81.0 | 71.7 | 0.79x | 2.00x | 1.77x |
| app-vdom | -0.1 | 6.8 | 46.6 | 5.3 | -0.01x | -0.02x | -0.00x |
| floor-empty | 0.0 | 0.0 | 0.0 | 0.0 | - | - | - |
| micro-array-callbacks | 2.5 | 2.8 | 35.5 | 4.4 | 0.90x | 0.56x | 0.07x |
| micro-array-push | -0.1 | 4.6 | 11.3 | 5.8 | -0.02x | -0.02x | -0.01x |
| micro-array-queue | -0.2 | 1.5 | 29.0 | 8.4 | -0.14x | -0.02x | -0.01x |
| micro-arrays | 0.0 | 0.8 | 23.3 | 1.7 | - | - | - |
| micro-calls | -2.0 | -5.7 | -10.9 | - | 0.35x | - | 0.18x |
| micro-global-vars | 0.5 | 5.2 | -4.4 | -1.7 | 0.10x | -0.29x | -0.11x |
| micro-int-math | -0.4 | -5.5 | -5.9 | -3.5 | 0.07x | 0.11x | 0.07x |
| micro-json-parse | 19.1 | 14.9 | 4.9 | 12.0 | 1.28x | 1.60x | 3.90x |
| micro-json-stringify | 4.2 | -0.6 | -1.1 | 1.7 | -7.15x | 2.54x | -3.84x |
| micro-props | -1.5 | -5.0 | -0.3 | -2.8 | 0.30x | 0.53x | 4.57x |
| micro-strings | 0.0 | -5.7 | -6.1 | -3.5 | - | - | - |
| octane-box2d | 1.0 | 9.8 | -0.9 | -3.3 | 0.10x | -0.30x | -1.16x |
| octane-code-load | - | -5.2 | -0.7 | -2.5 | - | - | - |
| octane-earley-boyer | - | 11.3 | -2.6 | -3.2 | - | - | - |
| octane-gbemu | 89.4 | 45.3 | 19.2 | 22.1 | 1.97x | 4.05x | 4.66x |
| octane-mandreel | 4,502 | 3,381 | 1,337 | 1,094 | 1.33x | 4.11x | 3.37x |
| octane-pdfjs | 94.0 | 163 | 65.4 | 48.2 | 0.58x | 1.95x | 1.44x |
| octane-regexp | 576 | 313 | 69.9 | 191 | 1.84x | 3.02x | 8.23x |
| octane-typescript | 4.3 | 55.3 | 24.3 | 1.7 | 0.08x | 2.51x | 0.18x |
| octane-zlib | 0.4 | 0.1 | 2.3 | 3.9 | 3.74x | 0.10x | 0.18x |
| page-youtube-all | 3,127 | 289 | 122 | - | 10.83x | - | 25.72x |
| page-youtube-base | 136 | 275 | 116 | - | 0.50x | - | 1.17x |
| tooling-acorn | 11.5 | 15.8 | 9.9 | 8.0 | 0.73x | 1.44x | 1.16x |
| tooling-babel-parser | 9.0 | 25.0 | 9.4 | - | 0.36x | - | 0.96x |
| tooling-csso | 30.4 | 30.0 | 24.3 | - | 1.01x | - | 1.25x |
| tooling-esprima | 2.6 | 15.0 | 9.3 | 1.6 | 0.17x | 1.63x | 0.28x |
| tooling-marked | 4.9 | 8.5 | 16.3 | - | 0.58x | - | 0.30x |
| tooling-postcss | 2.3 | 4.6 | 4.2 | - | 0.50x | - | 0.55x |
| tooling-prettier | 10.0 | 52.4 | 20.5 | - | 0.19x | - | 0.49x |
| tooling-source-map | 0.7 | 5.6 | 0.6 | 2.1 | 0.13x | 0.34x | 1.15x |
| tooling-terser | 6.0 | 59.4 | 19.6 | - | 0.10x | - | 0.31x |
| tooling-typescript-transpile | 308 | 487 | 156 | - | 0.63x | - | 1.97x |
| tooling-uglify | 2,418 | 52.4 | 19.9 | 22.1 | 46.18x | 109.56x | 121.67x |
| zoo-crypto | 1.3 | 11.2 | 40.4 | 7.9 | 0.12x | 0.16x | 0.03x |
| zoo-deltablue | 0.4 | -5.3 | -0.6 | -3.2 | -0.08x | -0.12x | -0.65x |
| zoo-navier-stokes | 7.5 | 9.7 | 4.3 | 12.9 | 0.78x | 0.58x | 1.73x |
| zoo-raytrace | 0.0 | -5.5 | -6.1 | -3.5 | -0.00x | -0.00x | -0.00x |
| zoo-richards | 65.9 | 3.2 | 10.4 | 2.1 | 20.43x | 31.58x | 6.33x |
| zoo-splay | 683 | 895 | 199 | 355 | 0.76x | 1.93x | 3.43x |

#### Empty-script floor

| engine | start (ms; Offscript and QJS-Wasm: host phases) | process wall (ms; Offscript includes the unit's Wasmtime compile) | peak RSS (MiB) |
| --- | ---: | ---: | ---: |
| Offscript | 5.8 | 16.6 | 20.9 |
| QJS | 11.1 | 11.1 | 3.3 |
| V8 jitless | 47.2 | 47.2 | 41.6 |
| Hermes | 9.0 | 9.0 | 4.3 |

#### Page scripts: top-level execution only (YouTube watch page, inert DOM shim)

Each cell: user-space instructions and cycles (G) above an empty script, time from process start to the end of the script (as in the start-up table, without subtracting the floor; wall clock, loaded host), peak RSS. Offscript and QuickJS-Wasm count only the run phase, after the runtime is loaded and the unit instantiated (Wasmtime's compile of the unit excluded, as when its native code is cached); QuickJS, V8 and Hermes count the whole process, which includes parsing the 2.6 MB script.

| workload | Offscript | QJS | V8 jitless | Hermes |
| --- | ---: | ---: | ---: | ---: |
| page-youtube-all | 2.06 instr; 0.50 cyc; 3,133 ms; 80 MiB | 1.99 instr; 1.38 cyc; 300 ms; 37 MiB | 0.76 instr; 0.57 cyc; 169 ms; 84 MiB | - |
| page-youtube-base | 2.01 instr; 0.58 cyc; 142 ms; 64 MiB | 1.75 instr; 1.25 cyc; 286 ms; 34 MiB | 0.70 instr; 0.49 cyc; 163 ms; 77 MiB | - |

#### Ahead-of-time compile cost: Offscript (`compile --link runtime`, warm runtime cache) and Hermes (`hermesc -O -emit-binary`), one CPU

| workload | script bytes | Offscript compile CPU ms | compiler peak MiB | unit Wasm bytes | native code bytes | Wasmtime compile ms | Wasmtime peak MiB | cached start ms | run-phase peak MiB | hermesc CPU ms | hermesc peak MiB | .hbc bytes | Offscript status |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 11,554 | 93.1 | 67 | 129,517 | 683,072 | 202 | 34 | 6.0 | 21 | FAIL | - | - | ok |
| app-classes | 15,891 | 134 | 67 | 101,269 | 520,640 | 133 | 39 | 23.7 | 25 | FAIL | - | - | ok |
| app-eventloop | 18,302 | 105 | 66 | 66,297 | 258,600 | 87.8 | 24 | 5.3 | 21 | 8.0 | 5 | 22,160 | ok |
| app-functional | 12,514 | 108 | 66 | 83,254 | 353,432 | 115 | 27 | 29.7 | 32 | 8.6 | 5 | 20,545 | ok |
| app-generators | 11,306 | 171 | 74 | 159,802 | 869,528 | 251 | 36 | 16.9 | 26 | FAIL | - | - | ok |
| app-json | 9,359 | 85.5 | 64 | 52,724 | 167,800 | 39.6 | 23 | 220 | 44 | 5.3 | 4 | 12,005 | ok |
| app-mapset | 12,133 | 99.4 | 65 | 66,889 | 239,024 | 82.0 | 27 | 141 | 30 | FAIL | - | - | ok |
| app-number | 11,168 | 75.8 | 65 | 60,252 | 224,224 | 53.9 | 23 | 5.4 | 21 | 6.3 | 4 | 15,654 | ok |
| app-objects | 11,002 | 82.9 | 65 | 56,614 | 192,656 | 46.3 | 24 | 8.3 | 22 | 6.8 | 4 | 13,265 | ok |
| app-proxy | 9,084 | 88.9 | 64 | 52,527 | 185,880 | 45.2 | 23 | 35.0 | 21 | 6.5 | 4 | 11,023 | ok |
| app-templating | 13,005 | 104 | 64 | 60,493 | 200,976 | 57.0 | 24 | 89.6 | 28 | 7.5 | 5 | 16,399 | ok |
| app-text | 13,166 | 104 | 65 | 63,447 | 206,944 | 50.2 | 24 | 96.1 | 25 | 9.1 | 5 | 19,207 | ok |
| app-typedarray | 12,600 | 106 | 65 | 62,473 | 237,280 | 73.9 | 25 | 150 | 28 | 7.6 | 4 | 15,111 | ok |
| app-vdom | 23,350 | 128 | 67 | 91,667 | 391,304 | 117 | 28 | 5.7 | 21 | 14.1 | 5 | 27,793 | ok |
| floor-empty | 2,043 | 61.5 | 63 | 20,334 | 56,448 | 11.5 | 19 | 5.8 | 20 | 2.4 | 4 | 2,105 | ok |
| micro-array-callbacks | 2,638 | 64.0 | 63 | 23,502 | 71,152 | 20.7 | 20 | 8.3 | 22 | 2.8 | 4 | 3,173 | ok |
| micro-array-push | 2,286 | 66.6 | 63 | 21,423 | 57,064 | 12.0 | 19 | 5.7 | 21 | 2.4 | 4 | 2,517 | ok |
| micro-array-queue | 2,324 | 62.3 | 63 | 21,931 | 61,248 | 17.9 | 19 | 5.6 | 20 | 2.9 | 4 | 2,604 | ok |
| micro-arrays | 2,647 | 66.8 | 63 | 25,682 | 72,144 | 16.0 | 20 | 5.8 | 21 | 3.4 | 4 | 3,140 | ok |
| micro-calls | 2,876 | 69.2 | 63 | 28,823 | 87,632 | 21.3 | 20 | 3.8 | 21 | FAIL | - | - | ok |
| micro-global-vars | 2,605 | 57.6 | 63 | 23,471 | 62,624 | 18.9 | 19 | 6.3 | 21 | 2.9 | 4 | 2,959 | ok |
| micro-int-math | 2,375 | 60.3 | 63 | 22,088 | 61,648 | 13.1 | 19 | 5.4 | 20 | 2.6 | 4 | 2,643 | ok |
| micro-json-parse | 2,728 | 62.4 | 63 | 24,027 | 70,752 | 20.8 | 19 | 24.9 | 28 | 2.9 | 4 | 3,420 | ok |
| micro-json-stringify | 2,683 | 64.6 | 63 | 23,844 | 70,672 | 15.7 | 19 | 10.0 | 24 | 2.6 | 4 | 3,297 | ok |
| micro-props | 2,888 | 61.0 | 63 | 25,656 | 75,928 | 19.7 | 20 | 4.3 | 21 | 3.1 | 4 | 3,804 | ok |
| micro-strings | 2,614 | 59.0 | 63 | 23,372 | 61,712 | 13.8 | 19 | 5.8 | 21 | 2.7 | 4 | 3,038 | ok |
| octane-box2d | 245,549 | 680 | 145 | 659,711 | 3,764,440 | 1,318 | 71 | 6.8 | 24 | 196 | 24 | 450,185 | ok |
| octane-code-load | 131,736 | 96.3 | 66 | 258,527 | 411,392 | 72.3 | 23 | 6.2 | 21 | 8.9 | 5 | 211,879 | run-error |
| octane-earley-boyer | 211,078 | FAIL | - | - | - | - | - | - | - | 69.0 | 14 | 233,782 | compile-error |
| octane-gbemu | 531,959 | 789 | 134 | 805,346 | 3,161,888 | 1,582 | 78 | 95.2 | 26 | 107 | 20 | 428,147 | ok |
| octane-mandreel | 5,016,251 | 21,809 | 742 | 10,777,214 | 37,981,984 | 7,113 | 379 | 4,508 | 248 | 4,190 | 465 | 11,535,188 | ok |
| octane-pdfjs | 1,482,047 | 1,329 | 197 | 2,594,576 | 6,863,208 | 1,681 | 91 | 99.8 | 54 | 2,829 | 91 | 2,329,210 | ok |
| octane-regexp | 142,548 | 374 | 82 | 411,444 | 1,038,248 | 353 | 43 | 581 | 41 | 33.5 | 9 | 159,782 | ok |
| octane-typescript | 2,530,196 | 1,526 | 246 | 3,951,928 | 10,083,968 | 3,017 | 134 | 10.1 | 35 | 621 | 49 | 2,052,284 | ok |
| octane-zlib | 212,351 | 89.6 | 67 | 419,068 | 548,096 | 68.6 | 23 | 6.2 | 22 | 6.6 | 5 | 199,639 | ok |
| page-youtube-all | 3,657,963 | 17,159 | 834 | 13,321,164 | 65,858,824 | 19,302 | 808 | 3,133 | 66 | FAIL | - | - | ok |
| page-youtube-base | 2,670,299 | 16,953 | 824 | 11,342,243 | 62,876,960 | 22,230 | 790 | 142 | 65 | FAIL | - | - | ok |
| tooling-acorn | 536,617 | 379 | 100 | 951,909 | 2,237,536 | 646 | 56 | 17.3 | 26 | 86.4 | 15 | 469,781 | ok |
| tooling-babel-parser | 808,738 | 1,122 | 161 | 1,484,249 | 4,899,784 | 1,145 | 86 | 14.8 | 29 | FAIL | - | - | ok |
| tooling-csso | 482,595 | 1,089 | 140 | 1,331,890 | 4,163,968 | 1,463 | 202 | 36.2 | 33 | FAIL | - | - | ok |
| tooling-esprima | 573,549 | 450 | 104 | 963,145 | 2,187,112 | 551 | 51 | 8.4 | 25 | 81.8 | 15 | 492,837 | ok |
| tooling-marked | 150,889 | 223 | 79 | 432,855 | 1,403,840 | 462 | 42 | 10.7 | 24 | FAIL | - | - | ok |
| tooling-postcss | 415,827 | 415 | 96 | 867,711 | 2,159,128 | 515 | 48 | 8.1 | 25 | FAIL | - | - | ok |
| tooling-prettier | 698,077 | 2,501 | 299 | 2,234,872 | 11,502,768 | 4,714 | 168 | 15.8 | 35 | FAIL | - | - | ok |
| tooling-source-map | 245,640 | 212 | 72 | 406,702 | 887,800 | 229 | 30 | 6.5 | 23 | 24.8 | 8 | 185,143 | ok |
| tooling-terser | 1,188,041 | 1,429 | 250 | 1,877,475 | 8,414,640 | 3,368 | 132 | 11.8 | 33 | FAIL | - | - | ok |
| tooling-typescript-transpile | 9,160,541 | 24,167 | 926 | 14,010,566 | 87,371,336 | 64,469 | 3,505 | 314 | 67 | FAIL | - | - | ok |
| tooling-uglify | 1,103,189 | 1,506 | 265 | 1,662,348 | 9,738,752 | 4,567 | 134 | 2,424 | 94 | 716 | 46 | 732,332 | ok |
| zoo-crypto | 67,205 | 242 | 73 | 169,231 | 728,848 | 275 | 35 | 7.1 | 22 | 25.8 | 7 | 71,310 | ok |
| zoo-deltablue | 44,881 | 131 | 66 | 81,304 | 336,928 | 116 | 26 | 6.2 | 21 | 9.6 | 5 | 30,703 | ok |
| zoo-navier-stokes | 32,585 | 103 | 66 | 75,793 | 338,168 | 130 | 25 | 13.3 | 23 | 10.1 | 5 | 22,269 | ok |
| zoo-raytrace | 47,170 | 135 | 67 | 94,921 | 419,384 | 146 | 29 | 5.8 | 21 | 11.7 | 5 | 38,294 | ok |
| zoo-richards | 34,952 | 112 | 65 | 64,908 | 264,760 | 91.4 | 24 | 71.7 | 21 | 7.9 | 5 | 21,592 | ok |
| zoo-splay | 30,712 | 104 | 65 | 57,456 | 226,776 | 79.5 | 23 | 689 | 167 | 7.7 | 5 | 17,857 | ok |

#### Failures and unsupported workloads

| workload | engine | status | error |
| --- | ---: | ---: | ---: |
| app-async | Hermes | compile-error | hermesc: async generators are unsupported; for await..of loops are currently unsupported |
| app-classes | Hermes | compile-error | hermesc: private properties are not supported |
| app-generators | Hermes | compile-error | hermesc: invalid statement encountered. |
| app-mapset | Hermes | compile-error | hermesc: invalid statement encountered. |
| micro-calls | Hermes | compile-error | hermesc: invalid statement encountered. |
| octane-code-load | Offscript | run-error | exit 1: error: guest execution; output: : error while executing at wasm backtrace:     0:   0x752d - <unknown>!fs_unit_run: thrown Wasm exception |
| octane-earley-boyer | Offscript | compile-error | exit 1: /data/ferro-agents/agents/perf-bench/target/bench/scripts/octane-earley-boyer-ferro/octane-earley-boyer.n.js:1578: Octal escape sequences are not allowed. Use the syntax '\x1c'. /data/offscript-ag |
| page-youtube-all | Hermes | compile-error | hermesc: Invalid expression encountered; async functions are unsupported |
| page-youtube-base | Hermes | compile-error | hermesc: Invalid expression encountered; async functions are unsupported |
| tooling-babel-parser | Hermes | compile-error | hermesc: invalid statement encountered.; Invalid expression encountered |
| tooling-csso | Hermes | compile-error | hermesc: Invalid expression encountered |
| tooling-marked | Hermes | compile-error | hermesc: private properties are not supported |
| tooling-postcss | Hermes | compile-error | hermesc: invalid statement encountered. |
| tooling-prettier | Hermes | compile-error | hermesc: private properties are not supported |
| tooling-terser | Hermes | compile-error | hermesc: invalid statement encountered. |
| tooling-typescript-transpile | Hermes | compile-error | hermesc: invalid statement encountered.; Invalid expression encountered |



## Reproducing

```sh
# a release build of the commit to measure, in its own worktree and target directory (jemalloc needs make on PATH)
git worktree add --detach ../perf-rerun 93595ce1b3e27051be459f7b069bd2d7b89c1356
(cd ../perf-rerun && CARGO_TARGET_DIR=../perf-rerun-target scripts/cargo.sh build --release --bin offscript)

# Offscript only; the reference engines come from bench/results/baseline.json after their hashes are checked
BENCH_OFFSCRIPT_CACHE=target/bench/offscript-cache-new scripts/bench.py run \
    --offscript ../perf-rerun-target/release/offscript --jobs 2 --output new.json
scripts/bench.py cold new.json --offscript ../perf-rerun-target/release/offscript   # optional: repeat the cold Wasmtime compiles
scripts/bench.py compare bench/results/baseline.json new.json
scripts/bench.py rank new.json
scripts/bench.py page --offscript ../perf-rerun-target/release/offscript --profile   # the YouTube cached visit
scripts/bench.py profile tooling-babel-parser --iterations 3                         # per-workload profiles, then
scripts/bench.py effects --profiles DIR --results new.json                          # the weighted ranking
```

`run` refuses to reuse a reference result whose workload script or engine binary differs from the one measured
(`--force-references` overrides, `--engines offscript,qjs,...` measures them instead). The whole Offscript pass took about
90 minutes with two workloads in flight.
