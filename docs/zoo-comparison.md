# Zoo comparison

`scripts/zoo-compare.py` estimates the scores Offscript might obtain on
[zoo.js.org](https://zoo.js.org/) using, separately for each benchmark:

`estimate = published_QuickJS × local_Offscript / local_QuickJS`.

These estimate Octane scores, not startup, preparation CPU, RSS or faults.
Higher throughput/latency scores are better. Zoo takes medians across GitHub
Actions machines after initial and weighted subsequent samples. CPU, compiler
and GC differences need not cancel. Validation against Hermes V1/V8 jitless uses
`error = (local_engine/local_QuickJS)/(published_engine/published_QuickJS)-1`.

## Sources and reference builds

Only six Zoo files are vendored in Offscript; they are not Zoo's complete
Octane set. This tool also downloads the nine remaining files, covering all
17 scores, including SplayLatency and MandreelLatency. Both the complete
17-score geometric mean and the six-vendored-throughput-score mean are
reported. A failed, timed-out or missing score invalidates its requested mean;
no successful subset is silently substituted. Three successful measurements
are required for each median. A pair stops after its first failure; warm-cache
priming failures are reported as failures, not measured samples.

The benchmark source pin is
[`a17d4e0a`](https://github.com/ivankra/javascript-zoo/tree/a17d4e0aabe52719fab1074f4b566d16d08a563c/bench).
Each file's SHA-256 is pinned in the script, reusing the existing six-file
manifest and checksum function from `bench-zoo-generalization.py`. Downloads,
extracted sources, tools, prepared scripts, logs and caches stay under `target/`.

The checksummed [20260303 release](https://github.com/ivankra/javascript-zoo/releases/tag/20260303)
provides the **exact published Linux amd64 binaries**, verified against both
hardcoded SHA-256 values and the fetched published data:

| Engine | Revision | Build / invocation |
|---|---|---|
| QuickJS-NG 0.12.1-22 | `610f849f1090e548c126516ae23dd3edc24c4cb5` | default Clang 23; `--script` |
| Hermes V1 | `b616636cbba0047aa77d417858ebb07b83000329` | default GCC 16; `-O -w` |
| V8 14.7.0 candidate | `7b1520bec222a4e10a330c181e814e3a6a293846` | Zoo's `v8_jitless` d8 binary; `--jitless` |

QuickJS's GCC variant and Hermes 0.13 are deliberately excluded. No Node
fallback is needed: this is the requested d8 revision. Tools record the
release metadata, commands, loader dependencies and any Nix library paths;
binary bytes remain unchanged. Linux needs Python 3.11.8+, `zstd`, `taskset`,
`ldd` and the release's shared libraries (notably ICU 78 and readline 8).
On Nix, `tools` resolves installed missing libraries without modifying binaries.

The release's [Hermes recipe](https://github.com/ivankra/javascript-zoo/blob/056b628e1ab0ba8d7fcd112023b0c7c2407461fa/engines/hermes-v1/Makefile)
uses Release CMake and `static_h`; QuickJS uses the Clang container and `make`.
Exact release outputs also reproduce compiler versions absent on this host.
We inspected [apply_transforms](https://github.com/ivankra/javascript-zoo/blob/a17d4e0aabe52719fab1074f4b566d16d08a563c/bench/bench.py)
and the release's [benchmark configuration](https://github.com/ivankra/javascript-zoo/blob/056b628e1ab0ba8d7fcd112023b0c7c2407461fa/bench/bench).
None of these engines needs hex or octal transforms. All receive Zoo's
print/console compatibility prelude; benchmark bodies and timing remain intact.
At this pin, configuration is in `harness/config.yml`; `runner.json` is absent
(some help text still names it). Newer `$262`/agent Test262 preludes are unrelated to
plain benchmark shells; the release configuration uses the print prelude.

## Running elsewhere

Given an existing **release** CLI at `target/release/offscript`, this one
shell command fetches tools, measures and renders the frozen report:

```sh
python3 scripts/zoo-compare.py tools && python3 scripts/zoo-compare.py run --cli target/release/offscript --cpu 2 --repetitions 3 --timeout 1800 --output target/zoo-raptor && python3 scripts/zoo-compare.py report target/zoo-raptor/results.json > target/zoo-raptor/report.md
```

Replace CPU **2** with a verified Raptor Lake **P-core** logical CPU; use
`lscpu -e=CPU,CORE,MAXMHZ` and the machine's topology to identify it. Keep its
SMT sibling idle, avoid E-cores, stop other substantial work, and use consistent
power/frequency settings. Affinity alone cannot prevent sibling/cache/power
contention. Use a fresh output directory for every run. `--cpu 14` or `15`
takes both historical host measurement-lock paths on the shared lane machine;
elsewhere a cache-local flock is used, or supply `--lock-file PATH` shared by
all local measurement jobs. Engines and repetitions run serially, rotating
engine order between repetitions. `--benchmarks richards` is a focused smoke
run, not a complete comparison. `--engines` can select a diagnostic subset.

Every run starts a fresh engine process. Offscript has four configurations:
default/cold, default/warm, `--tiered`/cold, `--tiered`/warm. Both cold and warm
have a precompiled runtime seeded by a separate tiny-script process. Cold
runs remove every non-runtime artifact before each sample. Warm runs prime
the script in a separate unmeasured process before the first sample. Private
caches are deleted after each benchmark; immutable runtime files use hardlinks,
so the harness does not retain a corpus of large compiled modules. Inherited
`OFFSCRIPT_*` tuning is removed. The snapshot records the CLI checksum,
source/prelude hashes, exact commands, affinity, timeouts, load and raw logs.
`report` uses the saved published JSON snapshot, never changing earlier results
because the live website has moved to another engine revision.

## First measurements on the shared lane host

2026-11-08, AMD Ryzen 9 7950X, CPU 15 (SMT sibling 31), three runs,
90-second process timeout. Start load: 26.19/23.68/25.91 on 32 logical CPUs;
governor: powersave. Busy host; these estimates need a quiet-machine repeat.
Frozen release CLI: `ee320280` (not a new runtime build from this tooling lane).
CLI SHA-256: `4fab53aa5e1a58ca57bb3c38058cff574b25bb98fc366c2d3d8ff0f2de832cee`.

Cells for references are **published/local**; the four Offscript columns
are **estimated Zoo scores**. Original per-run/local scores and full errors
are in the generated report and `target/zoo-compare/first/results.json`.

| Score | QJS pub/local | Hermes pub/local | V8 jitless pub/local | Default cold | Default warm | Tiered cold | Tiered warm |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Richards | 741/1,207 | 1,580/2,443 | 1,460/2,694 | 1,184 | 1,165 | 1,047 | 1,080 |
| DeltaBlue | 735/1,170 | 1,717/2,579 | 1,668/2,721 | 1,241 | 1,245 | 1,168 | 1,204 |
| Crypto | 746/1,219 | 1,721/2,965 | 1,132/1,950 | 1,431 | 1,420 | 1,417 | 1,426 |
| RayTrace | 1,347/2,508 | 4,938/7,928 | 4,152/7,503 | 2,167 | 2,046 | 2,088 | 2,054 |
| EarleyBoyer | 1,651/2,820 | 5,994/9,162 | 6,208/10,927 | 4,047 | 4,110 | 3,931 | 4,145 |
| RegExp | 233/410 | 548/944 | 2,506/4,528 | 496 | 500 | 471 | 483 |
| Splay | 2,494/3,435 | 5,150/4,079 | 6,780/7,130 | 3,739 | 3,624 | 3,781 | 3,745 |
| SplayLatency | 7,722/9,467 | 17,258/11,571 | 10,551/6,138 | 3,143 | 3,121 | 3,106 | 3,205 |
| NavierStokes | 1,149/1,914 | 3,133/4,768 | 1,811/3,204 | 2,931 | 3,194 | 2,182 | 2,183 |
| PdfJS | 3,325/5,518 | 9,022/14,396 | 8,540/14,561 | 4,308 | 4,389 | 2,615 | 3,643 |
| Mandreel | 579/1,008 | 1,416/2,429 | 838/1,483 | 595 | 597 | 509 | 565 |
| MandreelLatency | 3,592/6,132 | 10,010/15,876 | 1,593/2,810 | 4,479 | 4,332 | 1,726 | 2,005 |
| Gameboy | 5,218/8,330 | 8,626/14,755 | 7,417/12,059 | 4,947 | 4,973 | 2,498 | 4,166 |
| CodeLoad | 12,696/19,576 | 6,308/9,511 | 37,364/65,909 | 240 | 232 | 1,972 | 2,239 |
| Box2D | 2,834/4,756 | 7,292/11,649 | 4,578/6,830 | 2,885 | 2,793 | 1,106 | 2,522 |
| zlib | 1,338/2,256 | 1,404/2,218 | 1,619/2,909 | FAIL | FAIL | FAIL | FAIL |
| Typescript | 9,102/13,406 | 19,475/30,978 | 19,019/32,837 | 15,826 | 15,812 | 7,661 | 11,815 |

Geometric means below use all requested scores; FAIL means unavailable.

| Engine/configuration | Published/estimated 17 | Published/estimated vendored 6 |
|---|---:|---:|
| quickjs-ng | 1,933 | 1,078 |
| hermes-v1 | 4,127 | 2,682 |
| v8-jitless | 3,881 | 2,280 |
| offscript-default-cold | FAIL | 1,919 |
| offscript-default-warm | FAIL | 1,911 |
| offscript-tiered-cold | FAIL | 1,761 |
| offscript-tiered-warm | FAIL | 1,774 |

hermes-v1 validation (17/17): median absolute ratio error 6.3%; maximum 45.3% (SplayLatency).
v8-jitless validation (17/17): median absolute ratio error 5.4%; maximum 52.5% (SplayLatency).
Failures: zlib — offscript-default-cold, offscript-default-warm, offscript-tiered-cold, offscript-tiered-warm: priming timed out; timeout; zlib: missing score.
CodeLoad is a clear gap: local default/cold 370 vs QuickJS 19,576;
`--tiered`/cold reaches 3,041. Calibration errors preclude treating the
estimates as precise forecasts; timeouts identify this budget, not permanent incompatibility.

## Checks and remaining work

`python3 scripts/test-zoo-compare.py`: scope, parsing, exact build selection,
complete medians/means, normalization, cold-cache clearing and archive filtering.
All 15 preparations match pinned upstream transforms and expected score names.
Reference binaries pass shell smoke tests. No engine changes or Test262
directories. Repeat on a quiet P-core before treating these as fleet forecasts.
