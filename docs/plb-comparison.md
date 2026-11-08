# PLB binarytrees baseline

This session covers **binarytrees only**, inputs **15 and 18**. No other problem
was run. Sources are [PLB revision ad18b203](https://github.com/hanabi1224/Programming-Language-Benchmarks/tree/ad18b203dd1769724f4eea94fc3ac1e99f6593e0),
the last revision before 2025-08-02 UTC. The archive is SHA-256 checked.
[Published results](https://programming-language-benchmarks.vercel.app/typescript-vs-javascript)
were generated 2025-08-01 on AMD EPYC 7763, four cores. The checked-in
`scripts/plb-published.json` preserves the page's 81 rows and page checksum.
No engine code or host APIs were added.

## Reproduce

```sh
python3 scripts/plb-compare.py tools && python3 scripts/plb-compare.py run --problems binarytrees --cpu 15 --repetitions 5 --timeout 300 --output target/plb/binarytrees.json && python3 scripts/plb-compare.py report target/plb/binarytrees.json --output target/plb/binarytrees-report.md
```

`run` defaults to binarytrees, five repetitions and 300 seconds. The prior
all-problem partial run remains scratch at `target/plb/results.json`.
All generated files and runtime caches stay under this worktree's `target/`.
Requires Linux x86-64, Python 3.11+ with tarfile data filters, `zstd`, `uptime`,
`/bin/sh`, and `/data/ferro-agents/tools/spawnrss`. No Rust build is required.
The default Ferro executable is the newest executable `ferroscript-main-*`
by mtime in `/data/ferro-agents/probes`, resolved and hashed once.
For a quiet Raptor Lake box, install the same spawnrss helper, pin an idle
P-core and leave its SMT sibling idle; add `--cpu P --lock-file
target/plb/quiet.lock --spawnrss /absolute/path/to/spawnrss --ferro
/absolute/path/to/ferroscript` to the command (replace P with the CPU number).

## Method and adaptation

Pinned downloads: **Deno 2.4.3, Node 24.4.1, Bun 1.2.19**; Zoo release
**20260303**'s exact QuickJS-NG, Hermes V1 and V8-jitless binaries. Zoo pins,
flags and dependency lookup reuse the Zoo lane's fetch implementation.
`tools.json` saves executable hashes, commands and build metadata.
`node-jitless` is pinned Node with `--jitless`; `v8-jitless` is Zoo's V8 shell.
Deno runs `run --no-check`, whereas the site uses `deno compile` executables;
local TS emission and startup are included and can affect normalization.

All engines run sequential **1.ts / 1.js**. Only argument access is replaced:
TS original **line 2** (`Deno.args[0]`), JS original **line 10**
(`process.argv[2]`) becomes the same embedded input string. Zoo shells also
get `var console = {log: function(s) { print(s); }};`. There are no process,
Deno, require, filesystem, networking or worker polyfills. The separately
labelled native annotation variant changes TS **line 1** to
`function main(): void {`; the original file remains unchanged.
Every edit and generated source hash is recorded in the results JSON.

Fresh processes run on CPU 15 under both documented measurement-lock aliases
(`/data/ferro-agents/{,tools/}.measure-cpu-15.lock`). Engine order rotates
between repetitions. `uptime`, load, timestamp and order accompany every
input/repetition sample set; load over 16 is explicitly flagged. Wall time is
monotonic elapsed time around spawnrss; peak RSS, minor faults and user+sys
come from spawnrss's wait4, avoiding Python's inherited RSS high-water mark.
Output redirection uses a shell which execs the runtime; its startup is included.
All reported metrics are medians of five individual samples. A timeout kills
the process group and is reported as timeout, never as a failed answer or score.
Failed attempts also retain diagnostic resource metrics but receive no score.

Ferro's shared runtime cache is primed outside timing. Script/native-unit
artifacts are removed before each invocation, including non-runtime files
inside `runtimes/`. Parsing, checking, emission and benchmark compilation are
included. No `FERROSCRIPT_*` tuning environment is inherited.

Every successful sample is output-checked. Deno and Node first pass both
upstream fixtures (6 and 10); their answers must then agree for 15 and 18.
Upstream supplies no expected files for the site-sized inputs. The runner
records both reference hashes and compares all timed answers to that digest.
CRLF and whole-output trailing whitespace are normalized; internal whitespace
and line order remain significant. Wrong or unverified output has no score.

## Measured baseline

Measured 2026-11-08, Ryzen 9 7950X, CPU 15; probe
`ferroscript-main-6d38b8d1`, SHA-256
`9e79cf5dc6defa91429c4699b69d11dcd18cb78f359abc0c78f799148b8a9c89`.
**Load 51.44–73.89: every sample set exceeded 16. These are noisy-host numbers.**
Raw samples, uptime and diagnostics: `target/plb/binarytrees.json`; full generated
ratios/report: `target/plb/binarytrees-report.md`. No timeouts or wrong answers.
All 100 successful executions passed output checking; 20 native attempts failed
compilation (five per original/annotated variant and input). Independently,
the closed form `nodes(d) = 2^(d+1)-1` matched every successful output.

| Engine | 15 wall s | RSS MiB | CPU s | 18 wall s | RSS MiB | CPU s |
|---|---:|---:|---:|---:|---:|---:|
| ferro-ts-hints | 1.324 | 84.1 | 0.809 | 7.607 | 275.4 | 7.306 |
| ferro-ts-no-hints | 1.181 | 84.0 | 0.817 | 6.425 | 275.2 | 6.377 |
| ferro-js | 1.238 | 76.5 | 0.813 | 6.287 | 267.7 | 6.249 |
| deno | 0.402 | 96.1 | 0.190 | 0.925 | 262.1 | 0.895 |
| node | 0.204 | 81.3 | 0.171 | 1.681 | 293.0 | 1.658 |
| bun | 0.221 | 82.9 | 0.144 | 0.960 | 204.9 | 0.948 |
| quickjs-ng | 1.930 | 31.3 | 1.393 | 15.857 | 259.3 | 15.656 |
| hermes-v1 | 1.289 | 39.7 | 0.759 | 6.831 | 223.8 | 6.783 |
| node-jitless | 0.739 | 88.3 | 0.562 | 4.252 | 362.5 | 4.221 |
| v8-jitless | 0.791 | 33.8 | 0.492 | 3.658 | 174.6 | 3.637 |

Both native paths have **no execution score**; failure reasons are below.
Ferro .js/18 is 6.79× Deno, 3.74× Node, 0.40× QuickJS-NG, 0.92× Hermes,
1.48× Node-jitless and 1.72× V8-jitless by median wall time. Its peak RSS
is 267.7 MiB versus QuickJS-NG 259.3 and V8-jitless 174.6 MiB.
The current defaults lose substantially to JITs and V8 interpreter paths.
These results establish that the portable sequential suite path works.

## Native subset and hints

The original native failure is `function requires an explicit return type`
from the signature pass (`src/ir.rs`), at **main() on line 1**. Both recursive
helpers already declare returns. Adding only `: void` is semantics preserving,
but the separate experiment then fails: `unsupported type annotation
AnyKeyword; assertions and any are not escape hatches`. `checksum(node: any)`
and `createTree(...): any` require dynamic values outside this strict subset.
There is therefore no native execution score for either version.

Accepting the original program through the native path would require return
inference for main plus dynamic `any` semantics or safe recursive record
inference, nullable recursive child fields, and general JS expression support.
Current native schemas reject recursive aliases; only Math.sqrt is a supported
Math intrinsic, whereas this source calls Math.max. It also uses templates,
truthiness, logical OR, null leaves and a value-producing postfix decrement.
This needs broader native-subset work, not one missing annotation. Direct
unmodified host argument access would additionally need the documented harness.

The requested default `run --mode js` **does not apply the collected hints**:
`src/cli/mod.rs:535` selects the hint table, but the linked run branch at
line 559 calls `compile_program_cached` without it. Only the whole-module
branch at line 575 passes hints. This is an engine follow-up; no workaround
or alternative whole-module configuration is mixed into this baseline.

Three interleaved cold-script `perf stat -e instructions:u,cycles:u,task-clock`
runs on locked CPU 15 at input 18 gave median user instructions:

| Path | Instructions | Dispatch % | Properties % | Object creation % | Host GC % |
|---|---:|---:|---:|---:|---:|
| ferro-ts-hints | 112.134161G | 26.9 | 26.9 | 13.6 | 8.0 |
| ferro-ts-no-hints | 112.134140G | 26.9 | 26.5 | 13.9 | 8.0 |
| ferro-js | 112.085351G | 25.1 | 26.7 | 13.5 | 8.0 |

Hints/no-hints differ by **0.000019%** in instruction medians; TS/JS differ
by **0.0435%**. Apparent wall-time hint benefits/losses on this loaded host
do not establish a runtime effect. TS peak RSS is about 7.5 MiB higher than
JS at both inputs, consistent with added frontend work; retained allocator
capacity was not separately attributed.

Shares are exclusive instruction samples (`perf record -e instructions:u
-c 10000019`), one fresh process per path; no lost samples or throttling.
Initial period-1000003 captures throttled and were discarded. Perf-map names
were enabled with `FERROSCRIPT_PERF_MAP=1`; a private mount namespace bound
`target/plb/profile/tmp` over `/tmp` to keep Wasmtime maps in the worktree.
Counted runs had profiling disabled. Profiling stdout also matches the oracle.
Rounding and instruction sampling limit the shares; they are not wall shares.

At 18 the program creates **68,332,206 objects**, versus 6,444,382 at 15.
The leading leaves are `fs_call_scalar_split` (~24–26%), `fs_compact_store`
(~17%), and `create_object_literal` (~14%). Object initialization/stores and
recursive dynamic calls dominate; GC accounts for ~8% of sampled instructions.
Route direct recursive-call dispatch and compact two-field object creation
to runtime performance lanes. Hints alone cannot remove these object costs.

## Normalization limits

`report` computes site Deno × local Ferro / local Deno for TS paths, or site
Node × local Ferro / local Node for JS, using matching problem/input/source
rows only. It also predicts held-out Node, Bun and Deno from each other and
reports absolute percentage error. This calibrates wall time only, not RSS or
CPU. Published Bun/18 is **1-m.js**, a parallel variant, so our sequential 1.js
cannot honestly validate that row and it is excluded from calibration.

Held-out wall-time calibration errors (matching source rows only):

| Target ← anchor | Inputs | Median absolute error | Worst |
|---|---|---:|---:|
| Node ← Deno | 15,18 | 64.1% | 78.7% |
| Deno ← Node | 15,18 | 70.8% | 97.6% |
| Bun ← Deno | 15 | 28.9% | 28.9% |
| Bun ← Node | 15 | 40.6% | 40.6% |
| Node ← Bun | 15 | 28.9% | 28.9% |
| Deno ← Bun | 15 | 40.6% | 40.6% |

**Normalization is not validated to useful accuracy here.** Estimated site
times are illustrative, not predictions. For example, at 18 the formula gives
Ferro TS/hints 8.55 s, TS/no-hints 7.22 s and JS 3.95 s; changing the anchor
changes the answer substantially. A quiet machine is needed for absolute
numbers; startup, Deno compile-vs-run, GC policy and the site’s extra cores
also prevent a universal scaling factor.

## Next problems (not run)

Next: coro-prime-sieve, edigits, fannkuch-redux, fasta, helloworld, http-server,
json-serde, knucleotide, lru, mandelbrot, merkletrees, nbody, nsieve, pidigits,
regex-redux, secp256k1 and spectral-norm. Their paths are enumerated by the tool;
use an explicit comma-separated `--problems` selection after reviewing adapters.
Known blockers from source inspection: http-server needs HTTP/net/fetch/TLS;
json-serde needs filesystem and MD5/remote imports; JS spectral-norm/6.js needs
worker_threads. These are explicit unsupported results, not silent omissions.
fannkuch-redux, knucleotide, mandelbrot, nsieve and regex-redux lack TS/JS
sources in the pinned configuration; edigits lacks TS and fasta lacks JS.
Future adapters record exact replaced lines in JSON and must preserve the
algorithm; no Node/Deno APIs should be added to the engine for these benchmarks.
