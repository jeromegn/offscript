# JavaScript benchmarks

Use [the CLI setup](README.md#setup) and run from the repository root in
Bash on x86-64 Linux. Pick idle physical cores and a new output directory
for each run. Each suite uses its own reference engines and inputs.
Compare ratios within the same suite.

## Zoo and Octane

The [Zoo runner](../scripts/zoo-compare.py) needs Python 3.11+, `zstd`,
`ldd`, `taskset` and network access. It verifies the pinned Zoo sources
and binaries, then checks the published engine records at zoo.js.org.
Hermes V1 needs a GCC 16 compatible `libstdc++`.

```sh
python3 scripts/zoo-compare.py tools
python3 scripts/zoo-compare.py run --cli "$CLI" --cpu 2 --repetitions 3 --timeout 600 \
  --engines offscript-default-cold quickjs-ng hermes-v1 v8-jitless --output target/octane
python3 bench/report.py target/octane/results.json
```

Each program runs in three fresh processes per engine with rotated order.
Offscript starts with a primed runtime and empty script cache. The stock
harness measures execution. Splay and Mandreel each add a latency score,
giving 17 scores for 15 programs. Take each score’s median, divide by
QuickJS-NG’s median and take the geometric mean of those ratios.

The command runs all cases sequentially. For the published split across
CPUs 2–5, use `--benchmarks` with the groups in
[the recording](results/a67390f01/zoo.json) under `sources`. Give each
group a separate output directory. [Extra repeats](results/a67390f01/zoo-repeats.json)
are checks and do not enter the chart.

## Fixed work

This suite needs a C compiler, `perf stat` access and `taskset`. It uses
native QuickJS-NG 0.16.2 with Bowser’s Wasm configuration, Node.js 26.13.0
with `--jitless`, Hermes bytecode and Deno 2.9.8 with its JIT.
[The exact binary and script fingerprints](results/a67390f01/fixed.json)
are recorded per workload.

**Choose the reference first.** For the published configuration, set
`BOWSER_DIR` to a checkout containing
`vendor/page-quickjs/quickjs/{quickjs.c,quickjs.h}` and `MUSL_LIBC` to
musl’s static `libc.a`. Alternatively, point `BENCH_QJS` at the matching
executable. Its SHA-256 is
`3acbfde4efdddad1cde0f5e220f7be0d37c5c120870d4ba68ff4d53357021782`.

Without those external sources, run these two commands for a **local
comparison with stock QuickJS-NG**. Label the different baseline when
reporting your results.

```sh
scripts/build-quickjs-ng.sh
export BENCH_QJS="$PWD/target/tools/quickjs-ng/qjs"
```

Then fetch the [pinned inputs](sources.md) and run the 52 selected cases.
Selecting by name excludes the two page captures.

```bash
set -e
export BENCH_OFFSCRIPT_CACHE="$(mktemp -d "$PWD/target/fixed-cache.XXXXXX")"
python3 scripts/bench.py tools
mapfile -t cases < <(python3 -c 'import json; print(*json.load(open("bench/results/a67390f01/fixed.json"))["workloads"], sep="\n")')
[[ ${#cases[@]} == 52 ]] || exit 1
python3 scripts/bench.py fetch "${cases[@]}"
python3 scripts/bench.py run "${cases[@]}" --offscript "$CLI" \
  --engines offscript,qjs,v8-jitless,hermes,v8 --references none \
  --jobs 8 --cpus 8,9,10,11,12,13,14,15 --output target/fixed.json
python3 bench/report.py target/fixed.json
```

The [scoreboard](fixed-work.md) measures time per iteration with
runtime-linked Wasm for Offscript. For one core, use `--jobs 1 --cpus 8`.
Compare only successful cases with matching digests across all five
engines. Drop the empty control. In the published run Hermes could not
compile 12 cases, leaving 39. Take the geometric mean of QuickJS-NG time
divided by each engine’s time. For details by case, run
`python3 scripts/bench.py report target/fixed.json`.

## Cached Octane

This comparison and CLI startup need `perf stat`, `taskset`, `cc` and
the following tools. They use Bellard’s QuickJS 2026-06-04, Node.js 26.13.0
with and without its JIT, and Hermes bytecode. The Hermes v0.13.0 archive
contains a binary reporting 0.12.0, HBC 96.

```sh
scripts/build-quickjs.sh
python3 scripts/bench.py tools --skip-qjs
```

Use the Zoo sources from the first recipe. The [comparison runner](../scripts/bench-engine-compare.py)
checks their hashes. It uses an existing `target/tools/javascript-zoo`
checkout if present.

```sh
python3 scripts/zoo-compare.py tools
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 7 --reps 3 \
  --out target/cached-octane zoo
python3 bench/report.py target/cached-octane/zoo.json
```

After priming each script cache, the runner rotates engines over three
samples. The geometric mean includes 13 throughput scores and excludes
Splay latency. [The recording](results/a67390f01/cached.json) lists the
original groups on CPUs 0, 1 and 7. To run one group, append the program
names after `zoo`.

## CLI startup

Install the [comparison tools](#cached-octane) above. Startup needs no Zoo
sources. Use an empty output directory.

```sh
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 0 --reps 5 \
  --out target/cli-startup startup
python3 bench/report.py target/cli-startup/startup.json
```

Each process prints `ok`. The runtime cache is primed for both Offscript
variants. Only the script cache changes. Five rounds of four launches per
engine give 20 wall-time and peak RSS samples. Report their medians. Three
additional instruction-count runs are timed separately.
[Recorded startup samples](results/a67390f01/startup.json)
