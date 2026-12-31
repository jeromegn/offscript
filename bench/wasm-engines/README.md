# Offscript, Javy and StarlingMonkey

Recompute the [December 31 results](../../docs/benchmarks.md#javascript-engines-in-webassembly)
from the [recorded samples](../results/add7e35ac/wasm-engines.json) with Python alone.
Pass [the v0.1.0 samples](v0.1.0.json) for the December 22 run.

```sh
python3 bench/report.py bench/results/add7e35ac/wasm-engines.json
```

## Run locally

Use Linux x86-64 with Python 3.11+, Git, a C compiler, Node.js with npm
and about 4 GiB free under `target/`. Put an Offscript CLI on `PATH` with
its `offscript-runner-*` files beside it. The published samples used a
[build of `add7e35ac`](../build.md). Also add the release binaries for
[Javy 9.1.0](https://github.com/bytecodealliance/javy/releases/tag/v9.1.0) and
[Wasmtime 52.0.0](https://github.com/bytecodealliance/wasmtime/releases/tag/v52.0.0).
From the repository root, install the version of
[ComponentizeJS](https://github.com/bytecodealliance/ComponentizeJS)
that supplies both StarlingMonkey builds.

```sh
npm install --prefix target/wasm-tools --ignore-scripts --no-audit --no-fund @bytecodealliance/componentize-js@0.25.1
export PATH="$PWD/target/wasm-tools/node_modules/.bin:$PATH"
python3 bench/wasm-engines/run.py
python3 bench/wasm-engines/run.py --report target/wasm-engines.json
```

The default uses one available CPU. On an idle machine, add
`--cpus 6 9 11 14` to distribute the workloads over four physical cores.
Choose IDs from `lscpu -e=CPU,CORE,SOCKET`. All configurations of one
workload run serially on the same CPU. Use `--output PATH` to keep a
second run. Pass both paths after `--report` to pool the samples before
computing medians.

We ran twice on a Ryzen 9 7950X with Node.js 24.22.3 for the build.
We assigned CPUs in the order `6 9 11 14`, then `9 11 14 6`. The archive
lists the two CPU assignments for each workload in that order. Each
configuration has five launches per pass and 40 startup samples per pass.

## What runs

The [runner](run.py) wraps each of the 14 [application workloads](../workloads/)
in the same strict JavaScript function. The component calls it through a WIT
export so initialization and execution happen after the build snapshot.

| Label | Configuration |
| --- | --- |
| compiled | Standalone executable from `offscript compile` |
| run | `offscript run` from source with automatic tiering and a reusable cache |
| javy | `javy build` with the event loop enabled for the async workload |
| starling | Default `componentize-js` build |
| nightmonkey | The same component with `--nightmonkey` ahead-of-time JS compilation |

Offscript uses its bundled Wasmtime fork. The other three use
`wasmtime compile` followed by `wasmtime run --allow-precompiled` on
artifacts created in a private temporary directory. The components need
`-S http` to satisfy their imports. The workloads make no HTTP requests.

## Reading the results

- **Execution** measures each iteration inside JavaScript. Each fresh
  process runs four warmups and six timed iterations. Take the median of
  five process means, rotating launch order. This excludes startup and setup.
  Automatic tiering may continue during the timed iterations.
- **Ratios** are geometric means of per-workload time ratios. A value of
  2 in the Javy column on the `time / compiled` row means Javy took twice
  as long. The table requires matching result digests across all engines.
  The pairwise lines require agreement between the peer and both Offscript
  modes, so one peer's mismatch leaves the other comparisons intact.
- **Peak RSS** uses [wait4](../rsswrap.c) for the full process, including
  mapped code. The summary takes the median across launches, then workloads.
  It does not measure the incremental memory of another sandbox.
- **Startup** times a fresh process printing `ready` through exit, with
  prepared artifacts and warm file caches. Each configuration gets one
  untimed launch followed by 40 samples. The table shows medians.
