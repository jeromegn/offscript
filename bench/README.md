# Offscript benchmark suite

The [December 20, 2026 measurements](results/96f22a009/) cover the static
Linux CLI, Zoo and Octane, the [full fixed-work scoreboard](results/96f22a009/fixed.json),
HTTP and SSR. To inspect the scoreboard, run
`python3 scripts/bench.py report bench/results/96f22a009/fixed.json`.

`scripts/bench.py` measures Offscript against QuickJS-NG (Wasm-configured
reference build), V8 without its JIT (Node.js `--jitless`) and Hermes with
ahead-of-time bytecode on the workloads under `bench/workloads/`, and writes a
JSON scoreboard. `bench/RESULTS.md` holds earlier results and the ranked list
of where Offscript loses; `bench/results/baseline.json` is the scoreboard at
3662c9d with every engine (also QuickJS compiled to Wasm and V8 with its JIT, as
reference columns), `bench/results/trunk-93595ce1.json` and
`bench/results/trunk-868ae6ff.json` (eager) / `trunk-868ae6ff-lazy.json` (lazy
compilation, `run --lazy` below) the Offscript reruns at trunk 93595ce1 and
868ae6ff against the baseline's reference engines. Earlier write-ups are kept as
`bench/results/RESULTS-<commit>.md`.

**Scoreboard runs are expensive** (about 90 minutes of two cores for
Offscript alone, hours with every engine) and the host is shared, so the
default `run` measures **Offscript only** and takes the reference engines
(`qjs`, `v8-jitless`, `hermes`) from `bench/results/baseline.json`. It first
checks, per workload and engine, the SHA-256 of the assembled script and of the
engine's binaries against hashes recorded with the results, and refuses to merge
on a difference (`--force-references` overrides; naming the engines in
`--engines` measures them instead; `--references none` skips them).
`bench.py backfill-hashes FILE` adds the hashes to an older recording from this
checkout.

```sh
cargo build --release --bin offscript   # target/release/offscript; jemalloc's build needs `make` on PATH
# or a release build of another commit, in its own worktree and CARGO_TARGET_DIR, and pass --offscript
scripts/bench.py tools                    # QuickJS-NG (Wasm-configured reference build), Node.js, Hermes, Deno: pinned, SHA-256 checked
scripts/bench.py fetch                    # third-party sources, verified by SHA-256
scripts/bench.py run --jobs 2 --output /tmp/new.json            # Offscript + the baseline's reference engines
scripts/bench.py report /tmp/new.json                           # markdown tables
scripts/bench.py compare bench/results/baseline.json /tmp/new.json
scripts/bench.py lazy-pair app-vdom tooling-acorn --jobs 2     # eager and lazy interleaved on one core: lazy / eager
scripts/bench.py rank /tmp/new.json                             # losses against the best reference, by metric
scripts/bench.py cold /tmp/new.json                             # repeat the cold Wasmtime compiles (median of 3)
scripts/bench.py profile tooling-babel-parser --iterations 3    # perf record of the execution, Wasm functions named
scripts/bench.py effects --profiles DIR --results /tmp/new.json # losses weighted by their share of real code's cycles
                                                                # (--metric instructions: ratios that do not depend on the host's load)
scripts/bench.py page --profile --families DIR/page.families.json   # the YouTube watch page, as a cached visit
scripts/bench.py compile-phases octane-pdfjs                    # where the compile time goes
```

`run --lazy` (or `BENCH_OFFSCRIPT_LAZY=1`) measures Offscript compiling lazily
instead: the artifact that runs is the script itself, `offscript run --lazy
script.js`, whose first run compiles the top-level unit and the batches it calls
and keeps them (and their descriptors) in the CLI's cache, so the counted runs
find all of it, as eager runs find a unit's native code. Use a fresh
`BENCH_OFFSCRIPT_CACHE` for it (lazy entries are keyed by the script's text, not by a
Wasm hash, so the cold run is only cold in an empty cache). The compile columns
then give `compile --lazy --link runtime` (the top-level unit only), the cold
Wasmtime compile of that unit, and `first_use`: the first run of the full script,
with the batches compiled (instructions, cycles, wall, CPU, peak RSS). Pages and
modules stay eager, so `page --lazy` runs the page's
scripts as one script (the `page-youtube-*` workloads), eager against `run --lazy`,
from an empty cache (a first visit) and then cached. The cycle and wall differences
of two scoreboards recorded at different times are dominated by the host's load
(the instruction counts are exact), so `lazy-pair` interleaves eager and lazy on one
core, workload by workload. Lazy scoreboards
carry `offscript_mode: "lazy"` and each workload `mode: "lazy"`, and are otherwise
read by `compare`, `rank` and `effects` like the eager ones.

`run --quick zoo-richards ...` is the cheap loop for a lane: Offscript only,
`iterations_quick` where a workload has it. Set `BENCH_OFFSCRIPT_CACHE` to a fresh
directory for a new Offscript build (the CLI keys cached native code by
executable and unit).

Trunk's CLI keeps each unit's native code in its cache and maps it on later
runs, so the harness measures a **cached visit** (counted runs find the unit's
native code) and measures the cold Wasmtime compile separately: each unit is run
once with its cache entry removed (`unit-*-n<SHA-256 of the Wasm>-*.cwasm`), and
`cold` repeats that three times. Do not set `OFFSCRIPT_TIMINGS` for runs whose
peak RSS matters: it resets the kernel's peak counter at every phase.

Developer-only engines: `qjs-wasm` (QuickJS compiled to Wasm, run in Wasmtime as
a Wasm-sandboxed embedder would) needs `bench/qjs-wasm/build.sh` and
`cargo build --release --features bench-tools --bin qjs-wasm-host`; `v8` is Deno
with the JIT. Both are dropped from the current comparison.

## What is measured

Each workload becomes one classic script (prelude, the workload's parts, a
driver) that every engine runs unchanged. The script reports, through one
`BENCH {...}` line, how long its top level took (`init`), the workload's
`setup()`, and every iteration of `run()`, using `performance.now()` where the
engine has it and `Date.now()` otherwise (Offscript has no `performance`).

The primary metric is **user-space instructions** (`perf stat -e instructions:u`,
all threads), the second **user-space cycles** (`cycles:u`, closer to time across
engines with different IPC and less sensitive to preemption than wall time).
Both are the median over the runs of the N-iteration script minus the median of
the zero-iteration script, per iteration, so each engine's start-up, Wasmtime's
compile and the setup cancel. Wall time is reported only as a column, with its
minimum and spread; it is the noisiest metric on a shared host.

| Metric | How |
| --- | --- |
| Instructions, cycles | `perf stat -e instructions:u,cycles:u` of every run; at least five N-iteration runs per engine (three for a Offscript unit whose Wasmtime compile takes over 20 s, which each run repeats), and two zero-iteration runs. |
| Wall time | the sum of the iterations measured inside the script, median, minimum and relative range of the same runs; the start-up time is the process wall time of five plain zero-iteration runs (no `perf`). |
| Compile (AoT engines) | Offscript: `OFFSCRIPT_TIMINGS=1 compile --link runtime`, warm runtime cache: CPU seconds, peak RSS, the compiler's phase report, unit size; then Wasmtime's compile of the unit (the `Wasmtime compile` phase of `run unit.wasm`, ms and phase peak RSS) and the serialized native code size. Hermes: `hermesc` CPU seconds, peak RSS, `.hbc` size. Median of 3 (one for compiles over 15 s). |
| Start-up | the same script with 0 iterations: process wall time (QuickJS, V8, Hermes) or, for Offscript and QuickJS-Wasm, the host's `load runtime and instantiate` + `run` phases, with a unit's native code assumed cached; the empty script's cost is subtracted. |
| Memory | peak RSS of the whole process during the runs, taken from `wait4` by `bench/rsswrap.c` so that neither `perf` nor the Python harness (about 30 MiB) is counted; Offscript includes Wasmtime's compile of the unit and the loaded runtime, and the compile table gives the run-phase peak without the compile. |
| Correctness | every workload returns a digest of its result; digests must agree across engines. A mismatch is reported. |

**Scheduling.** One workload at a time runs on one pinned core (`taskset`; never
the merge gate's CPUs 2, 3 or their SMT siblings 18, 19; the idlest other cores
are picked), and the engines are interleaved: every repetition runs each engine
once, starting from a different one, so that a burst of load on the host hits all
of them. `--jobs N` measures N workloads at once on N cores. The host is shared
with other lanes' builds, so wall-clock numbers are noisy; the instruction
counts repeat to within 0.1% whatever the load, and cycles to within a few
percent.

## Engines

`bench.py run --engines` takes any of: `offscript`, `qjs`, `qjs-wasm`, `v8-jitless`,
`hermes` (the default set), `v8`, `offscript-t262`.

* **`offscript`: Offscript**, the release build (`target/release/offscript`,
  `cargo build --release`, thin LTO, jemalloc): `offscript run unit.wasm` on a
  unit compiled with `compile --link runtime` against the executable's cached
  runtime (the default path of `offscript run script.js`). Default GC heap
  settings (2 MiB initial). The compile cost is `compile --link runtime`
  (compiler CPU time and peak RSS) plus Wasmtime's compile of the unit.
  `offscript-t262` is the same with `target/test262/offscript` (the profile the
  merge gate and the agents build; Wasmtime and the host at opt-level 2, no
  LTO), kept as a secondary column.
* **`qjs`: QuickJS-NG (Wasm-configured reference build)**,
  built by `scripts/bench.py tools` (`scripts/build-quickjs-ng.sh`): a patched `quickjs.c` configured as for a Wasm
  embedding (`-DEMSCRIPTEN=1`, frame cap and musl libm), but a *native* x86-64
  build (`cc -O2`), run as `qjs -C script.js`. QuickJS compiled to Wasm and run
  inside Wasmtime with fuel metering is slower than native, so native numbers
  understate what a Wasm-sandboxed QuickJS pays. The script documents where it
  reads the patched sources.
* **`qjs-wasm`: QuickJS-NG compiled to Wasm**: the same sources compiled to
  `wasm32-unknown-unknown` by `bench/qjs-wasm/build.sh` (the same flags, shim and
  wasi-libc, a minimal embedding in `bench/qjs-wasm/runtime.c`), hosted by
  `src/bin/qjs-wasm-host.rs` (built only with `--features bench-tools`, so no other
  target depends on it) on Offscript's own Wasmtime configuration with
  its native code cached beside the module. No fuel metering
  (`QJS_WASM_FUEL=1` adds it).
* **`v8-jitless`: V8 without JIT**: Node.js v26.13.0 (V8 14.6) as
  `node --jitless bench/lib/node-launch.js script.js`: Ignition only, no
  Sparkplug, Maglev or TurboFan; `node-launch.js` evaluates the text as a global
  classic script. No other V8 flags.
* **`hermes`: Hermes ahead of time**: Hermes v0.13.0, each script precompiled
  with `hermesc -O -emit-binary -out x.hbc x.js` and run as `hermes x.hbc`, with
  no lazy, eager or GC flags. hermesc's CPU time, peak RSS and the `.hbc` size are
  the AoT compile cost shown next to Offscript's. Features Hermes lacks
  (`for await`, private fields `#x`, ...) make `hermesc` fail; those workloads
  are marked unsupported, not patched. Static Hermes (`shermes`) is not in any
  prebuilt release (v0.13.0's tarball has `hermes`, `hermesc`, `hvm`, `hbcdump`,
  `hdb`), so it is not measured.
* **`v8`: V8 with its JIT** (Deno 2.9.8, `bench/lib/deno-launch.js`), a reference
  only.

Fetched engines (`scripts/bench.py tools`, checked against these SHA-256 values,
cached in `target/bench/cache`, unpacked into `target/tools`):

| Engine | Version | URL | SHA-256 |
| --- | --- | --- | --- |
| Node.js (V8 jitless) | v26.13.0 | https://nodejs.org/dist/v26.13.0/node-v26.13.0-linux-x64.tar.xz | `d28a96af6c38596f6d9d97c0ee531c13d238d757742387d1928de822d959e997` (nodejs.org SHASUMS256.txt) |
| Hermes (`hermes`, `hermesc`) | v0.13.0 | https://github.com/facebook/hermes/releases/download/v0.13.0/hermes-cli-linux.tar.gz | `aead6eb0b8f563bb022354352eae32dad96c933330b6c1941b6db17674ca68ae` |
| Deno (V8 JIT, reference) | v2.9.8 | https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-unknown-linux-gnu.zip | `e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609` (the release's .sha256sum) |
| QuickJS-NG | 0.16.2 (Wasm-configured reference build, patched) | built from crates.io `rquickjs-sys` 0.14.0 (`scripts/quickjs-ng-source.sh`) and a patched `vendor/page-quickjs` copy by `scripts/build-quickjs-ng.sh` | n/a (source build) |

## Workload format

`bench/workloads/<id>/workload.json`:

```json
{
  "group": "octane",
  "description": "one line",
  "iterations": 20,
  "iterations_quick": 3,
  "async": false,
  "timeout": 300,
  "fetch": [
    {"name": "lib.js", "url": "https://...", "sha256": "<hash of the downloaded file>",
     "extract": "package/dist/lib.js"}
  ],
  "parts": [
    {"file": "lib.js", "wrap": "cjs", "as": "lib"},
    {"file": "input.js"},
    "bench.js"
  ]
}
```

* `fetch` entries are downloaded to `target/bench/cache/<sha256>` and copied to
  `target/bench/src/<id>/<name>`; `sha256` is that of the URL's content (the
  `.tgz` or `.zip` when `extract` names a member). Nothing third-party is
  committed unless it is small and licensed for it.
* `parts` are concatenated in order after the prelude. A part is a file name
  (looked up in the workload directory, then the fetched sources) or
  `@lib/x.js` (`bench/lib`), `@root/path` (repository), `@external/path` (a
  directory named by `external_dir` or `BENCH_EXTERNAL_<ID>`). Options:
  `cut` (drop everything from the last occurrence of the text), `replace`
  (`[[old, new], ...]`, each must match), `wrap: "cjs"` with `as` (CommonJS
  wrapper that binds `module.exports` to a variable) or `wrap: "iife"`.
* The parts must define `__bench`:

  ```js
  var __bench = {
    setup() {},          // optional, once, not timed per iteration
    run() { ... },       // one iteration of deterministic work; returns a value
    check(last) { ... }  // optional; returns a string digest of the result
  };
  ```

  With `"async": true`, `setup`, `run` and `check` may return promises, which
  the driver awaits. `check` should return something that depends on the
  computed result (a checksum), the same on every engine; `run` must be
  repeatable (state it keeps must not change its result or its cost).
* `bench/lib/octane-suite.js` adapts Octane's `BenchmarkSuite`; use it as a
  part after `base.js` and the benchmark file.
* `Math.random` is replaced by a fixed generator in the prelude, so every
  engine sees the same stream.
* Choose `iterations` so the run takes about one to three seconds on
  QuickJS-NG (or one iteration if one is already longer), and keep one
  iteration at least 5 ms (the timers of Offscript have millisecond
  resolution).

Authoring loop:

```sh
scripts/bench.py fetch <id>
scripts/bench.py try <id> --iterations 2     # all engines, digests compared
```

## Reading the numbers

* **Instructions vs cycles vs time.** Offscript executes more, simpler
  instructions at a higher IPC than the interpreters (about 3 against about 2.5 on
  `zoo-richards`), so its instruction ratio overstates its cycle and time ratios.
  Instructions are the number to track between commits (they do not move with
  load); cycles say how big the loss is in time without the host's noise; wall
  time is what a user would see on a quiet machine.
* **Reused references and cycles.** The reference engines' recorded cycles come from the window in which the
  baseline was measured (load average 28-38). Re-measured in a quiet window, QuickJS-NG, V8 jitless and Hermes
  used 1.54-1.68x fewer cycles (and the same instructions) while Offscript used about 0.9x of its scoreboard
  cycles, so a Offscript run recorded at a lower load looks about 1.4-1.5x better against the reused references
  than it is (`bench/results/calibration-868ae6ff.json`, `bench/RESULTS.md`). Compare instructions across runs;
  for cycles, measure the engines being compared in the same window (`run --engines offscript,qjs,... --references none`
  on a few workloads, or `lazy-pair` for eager against lazy).
* **Native vs Wasm QuickJS.** `qjs` is a native build and the fast reference;
  `qjs-wasm` is the same engine compiled to Wasm, which is what a Wasm-sandboxed
  QuickJS pays (about 1.3x the instructions of native). It runs without fuel
  metering; a host that meters it with fuel pays more than the numbers here show.
* **Compile and the cached start-up.** `offscript run unit.wasm` compiles the
  unit with Wasmtime on every run (no native-code cache for units in the CLI),
  so "cached start" adds the runtime load and instantiation to the `run` phase
  and leaves that compile out, which is what a host that caches native code
  pays. The compile table gives both costs, and the serialized native code
  size.
* **Memory.** For Offscript it includes the loaded runtime (about 41 MiB for an
  empty script: the runtime's native code, its heap, Wasmtime, and about 14 MiB of
  the CLI binary's own text) and, in the whole-process figure, the compile of the
  unit.
* **Hermes.** Hermes v0.13.0 has no ES6 classes (`class` is an invalid
  statement), private fields, `for await`, async generators or async functions
  in some positions; workloads using them are marked unsupported, not patched.

## Adding a workload to the scoreboard

Add `bench/workloads/<id>/workload.json` (and a `bench.js` that defines
`__bench`), check it with `scripts/bench.py try <id>` (all engines, digests
compared), regenerate `bench/sources.md` with `scripts/bench.py sources`, and
run `scripts/bench.py run <id> --output ...` to see it on every engine.

## Third-party sources

URLs, versions, licenses and SHA-256 hashes of everything fetched (or read
from outside the repository) are in `bench/sources.md`, generated from the
workload manifests by `scripts/bench.py sources`. Nothing third-party is
committed. The YouTube page scripts are Google's and are not redistributed: point
`BENCH_EXTERNAL_PAGE_YOUTUBE_ALL` / `..._BASE` (or `BENCH_PAGE_DIR`) at a local
copy; otherwise they are read from the workload manifest's `external_dir`.

## Web Platform benchmarks (`bench/web/`)

`bench/web/` holds the Web Platform measurements and conformance drivers
(console, text codecs, typed arrays, `WebAssembly`, web built-ins,
`CompressionStream`, Web Crypto, `fetch`, web globals, streams and
`URL`/`URLPattern`). Run its scripts from the repository root, e.g.
`python3 bench/web/web-platform/conformance.py`.
