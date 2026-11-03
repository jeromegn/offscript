# Benchmark results: Ferroscript at trunk 868ae6ff

Ferroscript (release build of `test262/trunk` 868ae6ff plus the profile-classifier fix of `scripts/bench.py`; the harness
additions of this commit (`--lazy`, `lazy-pair`, `page --lazy`, `page --families`, `effects --metric`) came after the eager run,
whose defaults they leave unchanged) against the three engines the scoreboard compares with: QuickJS-NG built like Bowser's page engine
(native), V8 jitless (Node.js v26.13.0 `--jitless`) and Hermes v0.13.0 with ahead-of-time bytecode. It was measured twice,
with the default eager compilation (`bench/results/trunk-868ae6ff.json`) and with lazy compilation (`run --lazy`,
`bench/results/trunk-868ae6ff-lazy.json`). The scoreboard is compared with the baseline (`bench/results/baseline.json`,
3662c9d, written up in `bench/results/RESULTS-3662c9d.md`) and with the previous rerun (`bench/results/trunk-93595ce1.json`,
`bench/results/RESULTS-93595ce1.md`). Every table of per-workload `compare` output, and the `effects` rankings, are in
`bench/results/tables-868ae6ff.md`.

How it was run:

* Only Ferroscript was measured. The reference engines' numbers are those of `baseline.json`, reused after `bench.py run`
  checked, per workload and engine, the SHA-256 of the assembled script and of the engine's binaries against the hashes
  recorded with the results (no `--force-references`; every check passed).
* A release build (`scripts/cargo.sh build --locked --offline --release --bin ferroscript`) in this worktree's own target
  directory, binary SHA-256 `a1ff2c5e...`. Eager run: `bench.py run --jobs 2`, cores 9 and 14, a fresh
  `BENCH_FERRO_CACHE`, host load average 7.5 at the start and 11.8 at the end. Lazy run: the same with `--lazy`
  (`ferroscript run --lazy script.js`; see `bench/README.md`), cores 14 and 11, a second fresh cache, load 11.5 to 6.8.
  Five N-iteration runs per workload (three for slow units), counted runs map the cached native code (a cached visit),
  the cold Wasmtime compile is measured separately.
* **The instruction counts are exact** (they repeat to within 0.01%). **The cycle counts are not comparable with the
  reference engines' cycles**: those were recorded at the baseline with the host's load average at 28-38 on three jobs, and
  the references' recorded cycles are 1.54-1.68x what 12 workloads re-measured on all four engines in one quiet window give,
  Ferroscript's scoreboard cycles 1.08-1.11x (section "Reading the cycle columns"). Wall time is reported by `report` only.

## Summary

* **Instructions**: against QuickJS-NG Ferroscript went from 4.26x the instructions (baseline) to 3.44x (93595ce1) to
  **1.01x** (eager; 1.03x lazy); against V8 jitless 11.12x to 8.90x to **2.62x** (2.67x); against Hermes 5.68x to 4.27x to
  **1.35x** (1.38x). It executes fewer instructions than QuickJS-NG on 22 of 49 iterating workloads (3 at 93595ce1), fewer than
  Hermes on 8 of 37, fewer than V8 jitless on 1 of 49. Against the previous rerun the geometric mean of instructions per
  iteration fell 71.6% (79.3% against the baseline).
* **Cycles** against the recorded references: 0.55x QuickJS-NG, 1.52x V8 jitless, 0.79x Hermes (eager), but the references'
  recorded cycles are inflated by their loaded window. On the 12 workloads re-measured in one quiet window the ratios are
  **0.84x, 2.77x and 1.75x** (QuickJS-NG, V8 jitless, Hermes; Hermes on 9 of them), so the recorded-reference figures
  understate Ferroscript's cost by about 1.4-1.5x. Treat the instruction ratios as the scoreboard.
* **Lazy against eager, interleaved on one core** (47 workloads): +2.2% instructions, +2.0% cycles, +2.7% peak RSS in a cached
  visit. Application, tooling and Octane workloads +0.4% to +0.7%; the Zoo programs +5.5% and the micro workloads +4.6%
  (`micro-global-vars` +47% instructions, `zoo-crypto` and `zoo-navier-stokes` +10-11%). A first run from an empty cache
  is faster and smaller for large scripts: `page-youtube-base` 12.4 s and 378 MiB against 26.8 s and 817 MiB.
  The two scoreboards' cycle and wall columns differ by +28% (application group) to -14% (tooling group) only because they were
  recorded at different times (section "Eager and lazy").
* **The YouTube watch page, cached visit** (`bench.py page`): 81 ms, 0.49 G instructions, 0.23 G cycles, 131 MiB against
  469 ms, 3.51 G, 1.62 G and 150 MiB at 93595ce1; the first visit 20.7 s and 942 MiB against 51.2 s and 1,845 MiB.
* **Peak memory** is unchanged since 93595ce1 (-0.7% geometric mean): 5.11x QuickJS-NG, 0.75x V8 jitless, 4.04x Hermes, a floor of
  24 MiB for an empty script against 3.4, 41.6 and 4.3 MiB.
* **Compile**: Ferroscript's compile plus Wasmtime's cold compile of the unit costs 11.0x hermesc's CPU time (19.0x at 93595ce1,
  22.9x at the baseline); the compiler alone 4.4x (10.8x, 11.6x).
* **Failures**: `octane-mandreel` no longer compiles (eager: `unknown local: failed to find name $fs_split_return0`; lazy: the
  same error when the 26th batch is compiled), a regression since 93595ce1 in function splitting. `octane-code-load` still fails
  ("Dynamic compilation of this source is not supported"). `octane-earley-boyer` now compiles and runs. Every other workload
  returns the references' digest.

## What changed

Geometric mean of Ferroscript's change over the workloads both runs measured (`bench.py compare`; negative is better):

| | instructions per iteration | cycles per iteration | peak RSS (see below) | compile instructions | compiler peak | Wasmtime cold compile | native code | cached start |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| eager against 93595ce1 | -71.6% | -77.3% | -0.7% | -47.9% | -17.9% | -15.6% | +6.7% | -59.9% |
| eager against the baseline | -79.3% | -83.5% | -45.6% | -53.8% | -17.8% | -43.4% | -13.8% | -81.2% |
| lazy against 93595ce1 | -70.5% | -74.8% | +1.6% | -76.3% (top-level unit) | -33.9% | -74.4% (top-level unit) | n/a | -49.0% |
| lazy against the baseline | -76.8% | -82.9% | -44.6% | -78.5% (top-level unit) | -31.3% | -82.9% (top-level unit) | n/a | -76.1% |

The cycle changes mix measurement windows (93595ce1 at load 28-35, this run at 7-13), so they exceed the instruction changes by
the load; the instruction changes are the work removed. Peak RSS against the baseline: the baseline measured a process that
also compiled the unit, the reruns a cached visit.

* **Largest instruction wins since 93595ce1**: `micro-array-queue` -99.5%, `micro-array-callbacks` -98.3%, `micro-arrays` -95.2%,
  `tooling-typescript-transpile` -92.2%, `micro-array-push` -90.4%, `app-proxy` -92.9%, `tooling-marked` -94.2%,
  `tooling-postcss` -90.0%, `app-functional` -80.9%, `tooling-babel-parser` -81.1%,
  `octane-typescript` -77.9%, `octane-pdfjs` -75.1%. The name-keyed variable lookup that was the largest family at 93595ce1
  (21% of the recoverable cycles) is 0.1% of real code's samples now.
* **Smallest**: `octane-regexp` -12.3%, `micro-json-stringify` -21.3%, `micro-json-parse` -24.9%, `zoo-splay` -29.8%,
  `zoo-navier-stokes` -33.3%, `app-json` -34.7%, `app-text` -34.8%.
* **Compile**: the compiler runs 47.9% fewer instructions (geometric mean; -37% to -60% per workload; `octane-pdfjs` -39%, the
  YouTube scripts -39%, `tooling-typescript-transpile` -47%), and the page's three inline scripts compile in a fraction of the time (below).
  Wasmtime's cold compile of the units fell 16% (geometric mean), native code grew 7%.

## Where Ferroscript stands

Ferroscript over each engine, geometric mean over the iterating workloads both ran (each run's own set, as `bench.py report`
prints it: 46 workloads for the baseline, 49 for the reruns, 37 for Hermes). Lower is better for Ferroscript, 1.00x is parity:

| reference | instructions: baseline | 93595ce1 | eager | lazy | cycles (recorded references): baseline | 93595ce1 | eager | lazy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| QuickJS-NG | 4.26x | 3.44x | **1.01x** | 1.03x | 3.25x | 2.35x | **0.55x** | 0.60x |
| V8 jitless | 11.12x | 8.90x | **2.62x** | 2.67x | 9.12x | 6.50x | **1.52x** | 1.66x |
| Hermes (37 workloads it can run) | 5.68x | 4.27x | **1.35x** | 1.38x | 4.84x | 3.34x | **0.79x** | 0.88x |

On the 45 workloads that all four runs measured (which controls for workloads that changed status) the instruction ratios
(baseline, 93595ce1, eager, lazy) are 4.31x, 3.29x, 0.99x, 1.01x against QuickJS-NG, 11.33x, 8.64x, 2.59x, 2.65x against V8 jitless
and 5.68x, 4.24x, 1.34x, 1.37x against Hermes (36 workloads); the cycle ratios 3.25x, 2.32x, 0.53x, 0.60x, 9.11x, 6.51x, 1.50x, 1.67x
and 4.74x, 3.33x, 0.78x, 0.87x.

By group (QuickJS-NG / V8 jitless / Hermes; the number of workloads is the same for the reruns, `tooling` has 8 workloads in the
baseline and 11 afterwards, `octane` swaps `octane-mandreel` for `octane-earley-boyer`):

| group | instructions: baseline | 93595ce1 | eager | lazy |
| --- | ---: | ---: | ---: | ---: |
| Zoo (6) | 1.69x / 2.89x / 2.47x | 1.55x / 2.65x / 2.27x | **0.81x / 1.38x / 1.19x** | 0.85x / 1.46x / 1.25x |
| Octane (7) | 3.12x / 7.18x / 5.16x | 2.98x / 6.85x / 4.92x | **1.30x / 3.13x / 2.01x** | 1.30x / 3.14x / 2.02x |
| tooling (8, then 11) | 3.74x / 12.45x / 4.85x | 4.38x / 13.00x / 4.59x | **0.94x / 2.80x / 1.85x** | 0.95x / 2.81x / 1.86x |
| app (14) | 4.81x / 12.40x / 6.95x | 3.78x / 9.76x / 5.63x | **1.38x / 3.57x / 2.08x** | 1.40x / 3.60x / 2.09x |
| micro (11) | 8.12x / 24.62x / 8.74x | 4.08x / 12.38x / 4.17x | **0.69x / 2.09x / 0.63x** | 0.72x / 2.19x / 0.66x |

| group | cycles (recorded references): baseline | 93595ce1 | eager | lazy |
| --- | ---: | ---: | ---: | ---: |
| Zoo | 1.21x / 2.41x / 2.02x | 1.18x / 2.35x / 1.98x | 0.40x / 0.80x / 0.67x | 0.42x / 0.84x / 0.71x |
| Octane | 2.43x / 6.53x / 4.56x | 1.91x / 5.14x / 3.59x | 0.70x / 1.94x / 1.23x | 0.71x / 1.99x / 1.26x |
| tooling | 2.48x / 8.45x / 3.98x | 2.23x / 6.72x / 2.96x | 0.56x / 1.68x / 1.19x | 0.48x / 1.44x / 1.03x |
| app | 3.79x / 9.83x / 5.88x | 3.01x / 7.81x / 4.84x | 0.74x / 1.92x / 1.18x | 0.95x / 2.46x / 1.50x |
| micro | 6.73x / 22.36x / 7.56x | 3.02x / 10.04x / 3.16x | 0.37x / 1.24x / 0.36x | 0.45x / 1.49x / 0.42x |

The tooling group's baseline set lacked `tooling-prettier`, `tooling-terser` and `tooling-typescript-transpile`, which failed
there; at 93595ce1 they joined and raised the instruction ratio. Ferroscript is ahead of QuickJS-NG on instructions in the Zoo
programs and the micro workloads, level on tooling (0.94x), behind on application code (1.38x) and Octane (1.30x), and behind V8
jitless in every group (1.38x to 3.57x).

### Reading the cycle columns

`calibration-868ae6ff.json` measures `ferro,qjs,v8-jitless,hermes` together on core 5 at load average 2 for 12 workloads
(`zoo-richards`, `zoo-deltablue`, `zoo-splay`, `tooling-acorn`, `tooling-esprima`, `tooling-terser`, `tooling-marked`, `app-vdom`,
`app-classes`, `micro-strings`, `app-json`, `octane-regexp`), interleaved, as the scoreboard does:

| reference | its recorded cycles over its cycles in the quiet window | its recorded instructions over its instructions there | Ferroscript cycles in the quiet window over its scoreboard cycles | Ferroscript over the reference, recorded references | the same, one window |
| --- | ---: | ---: | ---: | ---: | ---: |
| QuickJS-NG (12) | 1.54 | 1.000 | 0.90 | 0.60x | **0.84x** |
| V8 jitless (12) | 1.68 | 0.998 | 0.90 | 1.83x | **2.77x** |
| Hermes (9) | 1.66 | 1.000 | 0.93 | 1.14x | **1.75x** |

If the same factors held on all workloads, the cycle ratios of the table above would be about 0.77x, 2.3x and 1.2x. That is an
extrapolation from 12 workloads, not a measurement; a full same-window rerun of the three reference engines (about an hour of two
cores) would replace it. The cycle changes of Ferroscript itself between 93595ce1 (recorded at load 28-35) and this run (7-13)
are likewise exaggerated by the load, more than the 71.6% instruction change they follow.

## Eager and lazy

Lazy compilation (`run --lazy`) compiles the top-level unit and the functions that may run at load, and every other function
on its first call, in batches whose native code is cached for later visits. The scoreboard cycle columns of the two runs differ
by +28% (application workloads) and -14% (tooling) while their instructions agree within 1% for those groups: that is the host's
load in the two windows, not lazy compilation. `bench.py lazy-pair` interleaves both on one core per workload; 47 workloads (all but the page and empty-script ones, the two that fail, `octane-zlib` and
`tooling-typescript-transpile`), five repetitions each:

| group (workloads) | instructions | cycles | wall | peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Zoo (6) | +5.5% | +4.8% | +4.8% | +1.8% |
| Octane (6) | +0.4% | +1.0% | +0.9% | +2.7% |
| tooling (10) | +0.5% | +0.7% | +1.0% | +3.0% |
| app (14) | +0.7% | +0.6% | +0.4% | +3.4% |
| micro (11) | +4.6% | +4.0% | +3.9% | +2.2% |
| all (47) | **+2.2%** | **+2.0%** | +2.0% | +2.7% |

Outliers (lazy over eager): `micro-global-vars` +47.0% instructions and +37.8% cycles, `zoo-navier-stokes` +10.2% and +17.1%,
`zoo-crypto` +10.9% and +8.2%, `zoo-richards` +5.1%, `micro-calls` +4.6%, `micro-int-math` +3.4% and +4.8% cycles; `app-json`
peak RSS +33%. The scoreboard instruction counts agree (`micro-global-vars` +47.0%). The mechanism has not been profiled. These are
cached visits that execute more instructions per iteration, so it is steady-state code rather than compile cost; candidates (not
checked) are the lazy stubs and healed closures, the cheaper compilation tier of deferred bodies, and global-variable reads in
deferred code missing the eager path's read caches.

First use from an empty runtime-only cache, where lazy helps (CPU seconds of compile, Wasmtime and one run; peak RSS of the
cold run of the zero-iteration script):

| workload | eager | lazy first use | eager cold peak | lazy cold peak |
| --- | ---: | ---: | ---: | ---: |
| `tooling-typescript-transpile` (9 MB) | 65.6 s | 51.7 s | 1,509 MiB | 1,192 MiB |
| `page-youtube-all` | 30.2 s | 19.3 s | 839 MiB | 388 MiB |
| `page-youtube-base` | 26.8 s | 12.4 s | 817 MiB | 378 MiB |
| `tooling-prettier` | 7.2 s | 5.2 s | 213 MiB | 131 MiB |
| `tooling-uglify` | 5.9 s | 4.6 s | 130 MiB | 102 MiB |
| `tooling-terser` | 5.7 s | 4.2 s | 155 MiB | 112 MiB |
| `octane-pdfjs` | 5.1 s | 5.0 s | 151 MiB | 155 MiB |
| `octane-typescript` | 4.6 s | 4.3 s | 160 MiB | 124 MiB |

The lazy top-level unit is 0.47x the eager unit's Wasm (geometric mean), compiles in 0.62x the CPU time and 0.31x the Wasmtime
time. For small scripts the lazy cold run's peak is higher (geometric mean 97 MiB against 65 MiB over all workloads) because the
compiler stays resident for the batches. The eager first-use figure is the compile, Wasmtime's cold compile and one warm run.

The YouTube scripts as one script (`bench.py page --lazy`, `bench/results/page-868ae6ff-lazy.json`; pages themselves stay eager),
first visit from a cache holding only the runtime, then cached:

| script | first visit | first visit peak | cached visit: wall, instructions, cycles, peak RSS |
| --- | ---: | ---: | ---: |
| `page-youtube-base`, eager | 21.7 s, 229 G | 876 MiB | 56 ms, 0.26 G, 0.11 G, 58 MiB |
| `page-youtube-base`, lazy | 12.3 s, 139 G | 375 MiB | 56 ms, 0.27 G, 0.12 G, 61 MiB |
| `page-youtube-all`, eager | 22.3 s, 235 G | 876 MiB | 66 ms, 0.39 G, 0.14 G, 78 MiB |
| `page-youtube-all`, lazy | 12.9 s, 145 G | 405 MiB | 71 ms, 0.38 G, 0.15 G, 82 MiB |

Both modes return the same digest as QuickJS-NG and V8 jitless. As run-once workloads of the scoreboard (only the run phase after
instantiation is counted) the lazy cached visit executes 1.24x and 1.58x the eager instructions (200 M against 161 M, 264 M against 167 M);
the whole-process counts of the table above differ by +5% and -2%, and the difference was not traced (the run phase of a lazy
visit includes mapping and linking its cached batches).

## Ranked remaining losses

**Estimated effect on real code** = (the share of Ferroscript's cycles that a family of runtime functions takes in real code) x
(the part of those cycles that matching the best reference would save, 1 - 1/ratio). Real code is the tooling workloads and
Octane's TypeScript compiler and pdf.js, weighted 2/3, and the Wasm part of a cached YouTube visit, weighted 1/3. Shares come from `perf record` of the
execution of each workload on this build (`bench/results/profiles-868ae6ff/`, `bench.py profile`; the page's from
`bench.py page --profile --families`, 10,408 samples over 12 runs); a function belongs to a family by its name. The ratio is
Ferroscript over the best reference, geometric mean over the workloads that exercise the family. The ratio comes from cycles
in the first table (affected by the cycle caveat above, which shrinks every ratio, so the effects are underestimates and the
order is the evidence) and from instructions in the second (exact, but it overstates a loss by Ferroscript's higher IPC):

| rank | family | real code: share of cycles | page visit: share of cycles | weighted share | loss ratio, cycles | effect, cycles | loss ratio, instructions | effect, instructions |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | property access: hash lookups, prototype walk, stores | 33.5% | 2.5% | 23.2% | 1.27x | **5.0%** | 1.88x | **10.8%** |
| 2 | RegExp: engine and subject copy | 8.1% | 2.4% | 6.2% | 3.05x | **4.2%** | 5.25x | 5.0% |
| 3 | GC: Wasmtime copying collector | 11.8% | 0.0% | 7.9% | 1.20x | 1.3% | 2.17x | 4.2% |
| 4 | numbers: boxing, conversion, operators | 11.6% | 0.2% | 7.8% | 1.20x | 1.3% | 1.73x | 3.3% |
| 5 | strings | 2.1% | 1.1% | 1.8% | 2.70x | 1.1% | 5.08x | 1.4% |
| 6 | call dispatch | 21.7% | 0.4% | 14.6% | 1.02x | 0.3% | 1.68x | 5.9% |
| 7 | JSON, collections, array and generator built-ins | 0.3% | 0.0% | 0.2% | 1.35x | 0.1% | 2.78x | 0.1% |
| 8 | name-keyed variable and global lookup | 0.1% | 0.1% | 0.1% | 1.27x | 0.0% | 2.15x | 0.1% |

Property access is first by either metric, and the RegExp engine is second by cycles and third by instructions (call dispatch
is second by instructions, sixth by cycles). The page visit is only 9.3% Wasm now (the rest is mapping, linking, the
inline scripts' compile and the host), so the real-code profiles carry the ranking. Compared with 93595ce1 the first family
(name-keyed lookup, 21.4% recoverable) is gone, and compiled JavaScript itself is 4.7% of real code's cycles.

The ten biggest remaining losses, by instruction ratio to the best reference per workload (V8 jitless in every case; the
instruction ratios are exact, cycles ratios with the recorded references are in `tables-868ae6ff.md` and are understated 1.4-1.5x):

| # | workload | Ferroscript instructions per iteration | over QuickJS-NG | over Hermes | over V8 jitless | what the profile shows (share of samples) |
| ---: | --- | ---: | ---: | ---: | ---: | --- |
| 1 | `octane-regexp` | 5.03 G | 1.50x | 2.65x | **12.34x** | the RegExp engine's unnamed Wasm functions: `wasm[0]::function[182]` 38%, three more 13%; `fs_regex_builder_append` 9.4%, `fs_regex_write_units` 2.6%; 86% in Wasm |
| 2 | `app-objects` | 1.38 G | 3.06x | 4.02x | 7.27x | dictionary-mode objects: `propertymap_get` 11.9%, `propertymap_delete` 6.0%, `propertymap_set` 5.3%; `fs_string_write` 6.7%, `fs_call_scalar_explicit` 5.7% |
| 3 | `app-json` | 4.43 G | 3.18x | 4.98x | 6.77x | the transform around the native JSON: GC `collect_increment` 10.1%, `fs_call_scalar_explicit` 9.8%, `strict_equal` 8.7%, `fs_string_write` 7.4% |
| 4 | `micro-strings` | 0.21 G | 2.39x | 3.78x | 5.89x | `fs_string_write` 9.5%, generic calls to `charAt`/`charCodeAt`/`appendRange` (`fs_call_scalar_explicit` 7.4%, `fs_scalar_fallback` 5.1%, `fs_indexed_string_receiver` 4.5%, the three bodies 4.3-4.8% each) |
| 5 | `app-templating` | 1.12 G | 2.05x | 2.60x | 5.61x | GC 7.0%, `fs_string_write` 5.2%, the RegExp engine 7.4% (`function[182]`, `[179]`), `fs_require_call` 2.4% |
| 6 | `app-mapset` | 1.38 G | 1.05x | n/a | 4.98x | `propertymap_get` 19.8% (object keys), `fs_call_scalar_explicit` 12.1%, `fs_get_property_value_walk` 6.5%, collection find and cursor 7.4% |
| 7 | `tooling-marked` | 1.89 G | **0.07x** | n/a | 4.25x | RegExp: `function[182]` 18.6%, `fs_regex_write_units` 17.9%, `[277]` 6.1%, `[100]` 5.4%; 14x fewer instructions than QuickJS-NG, 4.25x more than V8 jitless |
| 8 | `micro-json-stringify` | 0.07 G | 0.49x | 0.71x | 4.07x | not profiled; ahead of QuickJS-NG and Hermes |
| 9 | `app-generators` | 1.82 G | 2.72x | n/a | 4.02x | GC 8.3%, `fs_get_property_value_walk` 7.5%, `variablemap_get` 5.2%, `Generator_resume` 5.1%, `new_function` 3.2% |
| 10 | `tooling-uglify` | 15.65 G | 1.80x | 2.48x | 3.98x | `get_own_prototype` 6.8%, `propertymap_get` 4.1%, `strict_equal` 3.9%, GC 3.6%; only 47.5% of samples are Wasm; the rest includes Cranelift's `regalloc2` after instantiation, i.e. run-time compilation of dynamic units (`eval`/`new Function`; which call was not traced) |

Next in line: `app-text` 3.98x (1.50x QuickJS-NG; RegExp engine 27%), `tooling-terser` 3.86x (1.74x), `tooling-source-map` 3.70x
(1.54x; `propertymap_get` 16%, `propertymap_set` 7.7%), `app-proxy` 3.65x, `octane-earley-boyer` 3.43x, and by cycles `octane-zlib`
(2.59x V8 jitless instructions: `fs_number_to_int32` 10.4%, `fs_unboxed_fs_bit_or` 5.5%, `fs_typedarray_get_f64_slow` 6.7%,
`ToNumber` 5.5%). Ahead of QuickJS-NG on instructions (22 of 49, ratio in parentheses): `micro-array-queue` (0.04), `tooling-marked` (0.07),
`micro-json-stringify` (0.49), `app-async` (0.54), `zoo-crypto` (0.60), `zoo-navier-stokes` (0.62), `app-eventloop` (0.63),
`micro-json-parse` (0.67), `micro-int-math` (0.71), `micro-array-callbacks` (0.79), `zoo-richards`, `micro-global-vars` (0.86),
`micro-arrays`, `zoo-deltablue` (0.87), `zoo-raytrace` (0.89), `micro-calls`, `app-vdom` (0.92), `tooling-esprima`,
`tooling-acorn`, `octane-typescript` (0.93), `tooling-babel-parser` (0.96), `tooling-typescript-transpile` (0.99).

Profiles have no call graphs (`perf_event_paranoid` is 2), so which JavaScript construct calls a shared function is inferred from
the source and the micro workloads.

## Compile cost against hermesc

Geometric mean over the 38 workloads both compile (Hermes cannot compile classes with private fields, async generators, `for await`
and others; Ferroscript compiles with `--link runtime` against a warm runtime cache, one CPU):

| | baseline | 93595ce1 | eager | lazy (top-level unit only) |
| --- | ---: | ---: | ---: | ---: |
| Ferroscript compile + Wasmtime cold compile, over hermesc CPU time | 22.9x | 19.0x | **11.0x** | 5.0x |
| the compiler alone, over hermesc CPU time | 11.6x | 10.8x | **4.4x** | 3.0x |
| peak RSS (the larger of compiler and Wasmtime), over hermesc's | 11.5x | 11.4x | 10.0x | 9.7x |
| serialized native code, over the `.hbc` file | 14.3x | 11.7x | 13.2x | n/a |

The lazy column leaves out the batches compiled at run time (see "Eager and lazy" for the all-in first-use cost). The
largest scripts, compile CPU, Wasmtime and hermesc (eager): `tooling-uglify` 1.11 s + 3.62 s against 0.72 s (182 MiB against
46 MiB), `octane-pdfjs` 0.90 s + 3.46 s against 2.83 s (the closest: 1.5x), `octane-typescript` 1.12 s + 2.84 s
against 0.62 s, `octane-earley-boyer` 0.81 s + 2.20 s against 0.07 s (436 MiB with Wasmtime), `octane-box2d` 0.43 s + 1.22 s against
0.20 s. Hermes cannot build the TypeScript compiler (`tooling-typescript-transpile`, 9 MB: 11.1 s compile, 53.0 s Wasmtime, 1.5 GiB)
or the YouTube scripts (10.0 s, 16.7 s and 0.8 GiB for `base.js`).

## Peak memory against the references

Peak RSS of the whole process while executing, a cached visit for Ferroscript (`FERROSCRIPT_TIMINGS` resets the kernel's peak
counter at each phase, so it is the run phase's), geometric mean over the workloads both ran:

| reference | baseline | 93595ce1 | eager | lazy |
| --- | ---: | ---: | ---: | ---: |
| QuickJS-NG (52) | 9.90x | 5.16x | 5.11x | 5.24x |
| V8 jitless (52) | 1.41x | 0.78x | 0.75x | 0.77x |
| Hermes (38) | 6.90x | 4.12x | 4.04x | 4.15x |

The floor is Ferroscript 23.9 MiB (24.7 lazy) for an empty script (the runtime's native code and heap, Wasmtime and the CLI binary's text)
against QuickJS-NG 3.4, Hermes 4.3 and V8 jitless 41.6 MiB, so the small workloads are 7-9x QuickJS-NG. The largest absolute peaks:
`zoo-splay` 690 MiB (QuickJS-NG 153, V8 jitless 347), `octane-zlib` 279 MiB (6.2 and 46.5), `tooling-esprima` 260, `tooling-babel-parser` 248,
`tooling-acorn` 215, `octane-typescript` 203, `app-json` 140 MiB (28 and 162). The cold run (the first, which compiles the unit with
Wasmtime) peaks at a geometric mean of 65 MiB (62 MiB at 93595ce1).

## The YouTube watch page as Bowser would run it, cached

`bench.py page` (`bench/results/page-868ae6ff.json`): the external scripts are cached units mapped from the CLI's cache, the three
inline scripts compile at their turn. One core, five warm runs after one that fills the cache:

| variant | wall ms | instructions | cycles | peak RSS | 93595ce1: wall, instructions, cycles, peak |
| --- | ---: | ---: | ---: | ---: | --- |
| full page | 81 | 0.49 G | 0.23 G | 131 MiB | 469 ms, 3.51 G, 1.62 G, 150 MiB |
| external scripts only | 46 | 0.28 G | 0.11 G | 81 MiB | 211 ms, 2.25 G, 0.75 G, 76 MiB |
| shim + `base.js` | 46 | 0.27 G | 0.11 G | 80 MiB | 238 ms, 2.19 G, 0.74 G, 73 MiB |

The scripts phase (compiling the inline scripts and running everything) takes 39.8 ms (369.5 ms), linking 10.4 ms (35.0 ms). By cycles
the visit is 35.7% allocator, hashing and collections, 21.9% host crossings and Wasmtime's runtime, 12.8% our compile of the inline
scripts, 10.0% mapping and linking, 6.7% Wasm top-level execution, 4.2% Wasmtime's compile of the inline scripts and 2.5% the RegExp engine
(`bench.py page --profile`; the 0.69 G cycles of inline-script compile at 93595ce1 are 0.04 G now). QuickJS-NG runs the same page as one
script in 1.95 G instructions, 1.31 G cycles, 276-300 ms and 37 MiB (recorded at 93595ce1). The first visit (runtime cached, none of the page's
scripts): 20.7 s, 942 MiB, 222 G instructions, 106 G cycles.

## Correctness and failures

All digests agree with the references' on every workload that runs, in both modes. Failures:

| workload | status | cause |
| --- | --- | --- |
| `octane-mandreel` | eager: compile error; lazy: run error | `unknown local: failed to find name $fs_split_return0` (the local is created at `src/function_splitting.rs:567`). Eager fails in the compiler; lazy compiles the top-level unit and fails when batch 26 is first called ("Lazy compilation of this function failed"). It compiled and ran at 93595ce1 (162 G instructions); `src/function_splitting.rs` changed since in `5138e42a`, `9197ae45`, `cb4c890b`, `a0661e3b`, `64fc0e30`, `25197191` and `f1f34927`; not bisected |
| `octane-code-load` | run error in both modes | "Dynamic compilation of this source is not supported" (indirect eval of the Closure Library and jQuery), unchanged since 93595ce1 |
| Hermes: 14 workloads | unsupported | `hermesc` rejects private fields, `for await`, async generators and functions, and other syntax (the reference's limitation, not patched) |

Fixed since 93595ce1: `octane-earley-boyer` (legacy octal escapes) compiles and runs with the references' digest.

## Not done, and what would settle it

* The reference cycles. A same-window rerun of the three reference engines (`bench.py run --engines qjs,v8-jitless,hermes`, about
  an hour on two cores) would turn the extrapolated 0.77x / 2.3x / 1.2x into measurements and make the cycle-weighted `effects`
  exact.
* The cause of lazy's extra work on `micro-global-vars` (+47%) and the Zoo kernels (+10%): profile `micro-global-vars` under
  `run --lazy` against `run`.
* `octane-mandreel`: bisect the function-splitting commits above.
* The lazy scoreboard's first-use and compile columns are for the default quick tier of deferred bodies (`FERROSCRIPT_LAZY_TIER`
  and `FERROSCRIPT_LAZY_BOOTSTRAP_TIER` unset).
* Left out of the pair comparison and so only measured by instructions: `octane-zlib`, `tooling-typescript-transpile`,
  `page-youtube-*`, `floor-empty`, `octane-mandreel`, `octane-code-load`.

## Reproducing

```sh
git switch agent/scoreboard-868ae6ff                     # 868ae6ff plus the harness changes
scripts/cargo.sh build --locked --offline --release --bin ferroscript
export BENCH_FERRO_CACHE=$PWD/target/bench/ferro-cache-new   # fresh for a new build; another for the lazy run
scripts/bench.py run --jobs 2 --output /tmp/eager.json                  # references from bench/results/baseline.json, hashes checked
scripts/bench.py run --jobs 2 --lazy --output /tmp/lazy.json            # with its own BENCH_FERRO_CACHE
scripts/bench.py compare bench/results/baseline.json /tmp/eager.json
scripts/bench.py compare bench/results/trunk-93595ce1.json /tmp/eager.json
scripts/bench.py lazy-pair --jobs 2 app-vdom tooling-acorn zoo-richards   # eager and lazy interleaved
scripts/bench.py profile tooling-babel-parser --iterations 3             # per-workload profiles (bench/results/profiles-868ae6ff)
scripts/bench.py page --profile --families DIR/page.families.json --output /tmp/page.json
scripts/bench.py page --lazy --output /tmp/page-lazy.json
scripts/bench.py effects --profiles DIR --results /tmp/eager.json [--metric instructions]
scripts/bench.py run --engines ferro,qjs,v8-jitless,hermes --cpus 5 --references none --output /tmp/calibration.json zoo-richards ...
```
