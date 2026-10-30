# Ferroscript benchmark suite

`scripts/bench.py` measures Ferroscript, QuickJS-NG built like Bowser's page
engine, V8 without its JIT (Node.js `--jitless`) and Hermes with ahead-of-time
bytecode on the workloads under `bench/workloads/`, and writes a JSON
scoreboard (full-JIT V8 through Deno stays as a reference column). `bench/RESULTS.md` holds the latest baseline and the ranked
list of where Ferroscript loses.

```sh
scripts/agent-cargo.sh build --bin ferroscript   # target/test262/ferroscript (the `ferro-t262` engine)
# the scoreboard's Ferroscript is a release build (jemalloc's build needs `make` on PATH):
cargo build --release --bin ferroscript --bin qjs-wasm-host      # target/release/ferroscript
bench/qjs-wasm/build.sh                          # QuickJS-NG compiled to Wasm, like Bowser's (needs clang with wasm32)
scripts/bench.py tools                           # QuickJS-NG (bowser flavour), Node.js, Hermes, Deno: pinned, SHA-256 checked
scripts/bench.py fetch                           # third-party sources, verified by SHA-256
scripts/bench.py run --output /tmp/new.json      # ferro,qjs,qjs-wasm,v8-jitless,hermes
scripts/bench.py report /tmp/new.json            # markdown tables
scripts/bench.py compare bench/results/baseline.json /tmp/new.json
scripts/bench.py profile zoo-splay               # perf record of a Ferroscript run
```

`run --engines ferro --jobs 4 --quick zoo-richards ...` is the cheap loop for
a lane: Ferroscript only, `iterations_quick` where a workload has it.

## What is measured

Each workload becomes one classic script (prelude, the workload's parts, a
driver) that every engine runs unchanged. The script reports, through one
`BENCH {...}` line, how long its top level took (`init`), the workload's
`setup()`, and every iteration of `run()`, using `performance.now()` where the
engine has it and `Date.now()` otherwise (Ferroscript has no `performance`).

| Metric | How |
| --- | --- |
| Compile (Ferroscript) | `FERROSCRIPT_TIMINGS=1 ferroscript compile --link runtime`, warm runtime cache, pinned to one CPU: CPU seconds (rusage), peak RSS (wait4 `ru_maxrss`), the compiler's own phase report, unit size. Median of 3. |
| Wasmtime compile | the `Wasmtime compile` phase of `ferroscript run unit.wasm` (ms and phase peak RSS). The CLI has no native-code cache for units, so every `run` of a unit pays it. |
| Start-up | the same script with 0 iterations: `init` + `setup` in script, process wall time, instructions, and for Ferroscript `load runtime and instantiate` + `run` (the cost with the unit's native code already cached). |
| Steady state | N iterations. Instructions are `perf stat -e instructions:u` of the N-iteration process minus the 0-iteration process (all threads, user space), so Wasmtime's compile, runtime load and setup cancel. Wall time is the sum of the per-iteration times measured inside the script. |
| Memory | wait4 `ru_maxrss` of the whole process during the N-iteration run (includes Wasmtime's compile of the unit for Ferroscript); Ferroscript's `run`-phase peak (`VmHWM` reset when the phase starts) is reported beside it. |
| Correctness | every workload returns a digest of its result; digests must agree across engines. A mismatch is reported. |

Runs are pinned with `taskset` to the idlest cores that are not the merge gate's
CPUs 2, 3 or their SMT siblings 18, 19 (`--cpus` overrides). The host is shared
with other lanes, so wall-clock times carry noise: the harness records the load
average, repeats runs and reports medians and the relative spread, and the
instruction counts (which do not depend on load) are the primary metric.

## Engines

`bench.py run --engines` takes any of: `ferro`, `qjs`, `qjs-wasm`, `v8-jitless`,
`hermes` (the default set), `v8`, `ferro-t262`.

* **`ferro`: Ferroscript**, the release build (`target/release/ferroscript`,
  `cargo build --release`, thin LTO, jemalloc): `ferroscript run unit.wasm` on a
  unit compiled with `compile --link runtime` against the executable's cached
  runtime (the default path of `ferroscript run script.js`). Default GC heap
  settings (2 MiB initial). The compile cost is `compile --link runtime`
  (compiler CPU time and peak RSS) plus Wasmtime's compile of the unit.
  `ferro-t262` is the same with `target/test262/ferroscript` (the profile the
  merge gate and the agents build; Wasmtime and the host at opt-level 2, no
  LTO), kept as a secondary column.
* **`qjs`: QuickJS-NG**, `scripts/build-quickjs-ng.sh --bowser`: Bowser's
  patched `quickjs.c` with its `-DEMSCRIPTEN=1`, frame cap and musl libm, but a
  *native* x86-64 build (`cc -O2`), run as `qjs -C script.js`. Bowser itself
  runs QuickJS compiled to Wasm inside Wasmtime with fuel metering, which is
  slower than native, so native numbers understate what Bowser pays.
* **`qjs-wasm`: QuickJS-NG as Bowser runs it**: the same sources compiled to
  `wasm32-unknown-unknown` by `bench/qjs-wasm/build.sh` (Bowser's flags, shim and
  wasi-libc, a minimal embedding in `bench/qjs-wasm/runtime.c`), hosted by
  `src/bin/qjs-wasm-host.rs` on Ferroscript's own Wasmtime configuration with
  its native code cached beside the module. No fuel metering
  (`QJS_WASM_FUEL=1` adds it).
* **`v8-jitless`: V8 without JIT**: Node.js v26.13.0 (V8 14.6) as
  `node --jitless bench/lib/node-launch.js script.js`: Ignition only, no
  Sparkplug, Maglev or TurboFan; `node-launch.js` evaluates the text as a global
  classic script. No other V8 flags.
* **`hermes`: Hermes ahead of time**: Hermes v0.13.0, each script precompiled
  with `hermesc -O -emit-binary -out x.hbc x.js` and run as `hermes x.hbc`, with
  no lazy, eager or GC flags. hermesc's CPU time, peak RSS and the `.hbc` size are
  the AoT compile cost shown next to Ferroscript's. Features Hermes lacks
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
| QuickJS-NG | 0.16.2 (Bowser's patched copy) | built from `vendor/rquickjs-sys` and Bowser's `vendor/page-quickjs` by `scripts/build-quickjs-ng.sh --bowser` | n/a (source build) |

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
  iteration at least 5 ms (the timers of Ferroscript have millisecond
  resolution).

Authoring loop:

```sh
scripts/bench.py fetch <id>
scripts/bench.py try <id> --iterations 2     # all engines, digests compared
```

## Reading the numbers

* **Instructions vs time.** Ferroscript executes more, simpler instructions at
  a higher IPC than QuickJS (it was about 5 against about 3 on `zoo-richards`),
  so its instruction ratio overstates its time ratio; the instruction count is
  the stable number to track between commits, the in-script time is what a
  user sees. Both are reported.
* **Native vs Wasm QuickJS.** `qjs` is a native build and the fast reference;
  `qjs-wasm` is the same engine compiled like Bowser's page engine
  (`bench/qjs-wasm/build.sh`, run by `src/bin/qjs-wasm-host.rs` on Ferroscript's
  own Wasmtime configuration, with its native code cached beside the module),
  which is what Bowser pays today. Build it with
  `bench/qjs-wasm/build.sh && scripts/agent-cargo.sh build --bin qjs-wasm-host`.
  It runs without fuel metering (`QJS_WASM_FUEL=1` adds it); Bowser meters its
  page engine, which costs QuickJS more than the numbers here show.
* **Compile and the cached start-up.** `ferroscript run unit.wasm` compiles the
  unit with Wasmtime on every run (no native-code cache for units in the CLI),
  so "cached start" adds the runtime load and instantiation to the `run` phase
  and leaves that compile out, which is what a host that caches native code
  pays. The compile table gives both costs, and the serialized native code
  size.
* **Memory.** Peak RSS comes from wait4 of runs without `perf`. For Ferroscript
  it includes the loaded runtime (about 41 MiB for an empty script: the runtime's
  native code, its heap and Wasmtime) and, in the whole-process figure, the
  compile of the unit; the run-phase peak excludes that compile.
* **A shared, loaded host.** Wall-clock times were taken on a host with a load
  average of about 20 on 32 CPUs. Each cell shows the median of the runs and half
  the relative range; treat differences under about 10% as noise and use the
  instruction counts for small changes.

## Adding a workload to the scoreboard

Add `bench/workloads/<id>/workload.json` (and a `bench.js` that defines
`__bench`), check it with `scripts/bench.py try <id>` (all engines, digests
compared), regenerate `bench/sources.md` with `scripts/bench.py sources`, and
run `scripts/bench.py run <id> --output ...` to see it on every engine.

## Third-party sources

URLs, versions, licenses and SHA-256 hashes of everything fetched (or read
from outside the repository) are in `bench/sources.md`, generated from the
workload manifests by `scripts/bench.py sources`. Nothing third-party is
committed. The YouTube scripts are read from `/data/ferro-agents/bench/youtube`
(override with `BENCH_EXTERNAL_PAGE_YOUTUBE_ALL` / `..._BASE`); they are Google's
and are not redistributed.
