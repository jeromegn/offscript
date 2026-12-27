# Development benchmarks

Use the [benchmark index](README.md) for the website charts. This guide covers individual probes, regression checks and historical experiments. Run commands from the repository root. Some experiments depend on local captures, matching reference binaries or a specific kernel. The table lists those dependencies.

## Shared prerequisites

Rust measurement tools live in [probes/](probes/). Their Cargo target names
stay the same, so build them with `--example NAME`. The [HTTP fixtures](http/)
and [native TypeScript workloads](native-typescript/) also feed regression
tests. See the [sandbox checks](../docs/rust-sandboxes.md#exercise-the-host)
for the corpus and memory probes.

Use [the build environment](build.md#environment) for Rust binaries. The wrapper writes to `target/test262/` and `target/test262/examples/`. Instruction counts require Linux `perf stat -e instructions:u` access. Pick idle cores with `taskset`. Build only the binaries you need.

```sh
./scripts/agent-cargo.sh build --bin offscript
./scripts/agent-cargo.sh build --features http --bin offscript --bin offscript-http --bin http-bench
./scripts/agent-cargo.sh build --features bench-tools --bin js --bin navier --bin profile --bin wasm-bench --bin qjs-wasm-host
```

## Find a benchmark

| Family | Tracked paths | Prerequisites and inputs | Default or typical outputs | Reproducibility |
| --- | --- | --- | --- | --- |
| [Performance gate](#mechanical-performance-gate) | [scripts/perf-gate.py](../scripts/perf-gate.py) | Built `offscript`, `perf`, `vendor/javascript-zoo/bench/` | Stdout and optional `--record` JSON | Local (baseline file optional) |
| [Runtime iteration loop](#fixed-work-runtime-iteration-loop) | [scripts/runtime-loop.sh](../scripts/runtime-loop.sh), [scripts/runtime-loop.py](../scripts/runtime-loop.py), [bench/probes/runtime_helper_counts.rs](probes/runtime_helper_counts.rs) | `perf`, `systemd-run`, optional `bench/workloads/` sources | `target/runtime-loop-work/` | Local (uses `$OFFSCRIPT_AGENT_ROOT` slots) |
| [Benchmark repros](#correctness-reproductions-from-benchmarks) | [bench/repros/](repros/README.md) | Built `offscript`, optional fetched `octane-code-load` | Stdout or user output directory | Local (`make-code-load-repro.py` fetches) |
| [Language, object, GC, async, and built-ins](#language-object-call-gc-and-built-in-microbenchmarks) | `bench/{async,collections,gc,memory,objects,sweep}/`, `bench/{arguments,call}-cost*`, [bench/probes/interp_props.rs](probes/interp_props.rs) | Built `offscript` or `interp_props`, `perf`, optional `node`/`qjs` | Stdout, TSV, or `target/sweep/` | Local (`sweep/builtins.py` defaults to host tool paths) |
| [Startup and retained Stores](#startup-and-retained-store-instances) | `bench/startup/`, [bench/probes/startup_instances.rs](probes/startup_instances.rs), [bench/probes/precompile_startup.rs](probes/precompile_startup.rs) | Built `offscript`, precompiled runtime dir, `perf` | User `--out` directory | Local |
| [Tier 0 and lazy compilation](#tier-0-interpreter-preparation-and-page-load-probes) | `bench/tier0/`, `bench/probes/tier0_*.rs`, `scripts/bench-lazy-*.py`, `scripts/lazy-milestones*.py`, `bench/milestones/` | Built probe examples, `perf`, optional external YouTube scripts | User `--work` or `--out` directory | Mixed (page scripts need external YouTube fixtures) |
| [Live Tier 2 branch guidance](#live-tier-2-promotion-and-branch-guidance) | [bench/tier2/branch-feedback.mjs](tier2/branch-feedback.mjs) | Built `offscript` with `http` or `unikernel-vm` | HTTP responses and `/__offscript/metrics` | Local |
| [Frontend and cache reuse probes](#lazy-compilation-milestones-and-frontendcache-probes) | `scripts/{parallel-frontend-measure,rename-reuse-probe,wasmtime-cache-probe,prepare-independent-corpus}.py`, `bench/probes/{frontend,unit_reuse,native,call_run}_*probe.rs` | Prebuilt candidate/base binaries, `perf`, assembled inputs | User `--out` or `target/independent-corpus/` | Mixed (`rename-reuse-probe.py` uses `$OFFSCRIPT_AGENT_ROOT`) |
| [Web Platform and WebAssembly](#web-platform-and-webassembly-harnesses) | `bench/web/*`, [scripts/bench-web-assembly.py](../scripts/bench-web-assembly.py), `bench/probes/web_*` | Built `offscript`, `perf`, optional fetched WPT under `target/` | `target/web-*` or user `--out` | Historical host paths (pinned Nix Node and shared page) |
| [Intl sizing, cold start, and formatting](#intl-sizing-cold-start-and-formatting) | `bench/intl/`, [bench/probes/intl_guest_probe.rs](probes/intl_guest_probe.rs) | Offline crates.io cache, `wasm32-unknown-unknown`, `perf`, optional CLDR zip | `bench/intl/results/`, `target/intl-measure/`, or `--out` | Mixed (some scripts pin Nix Node or shared page) |
| [Dev HTTP, SSR renderer, and memory profiles](#development-http-ssr-renderer-and-memory-profiling) | [bench/ssr/renderer.py](ssr/renderer.py), `scripts/{bench,profile,diagnose}-http*.py`, [src/bin/http-bench.rs](../src/bin/http-bench.rs) | `offscript-http`, `http-bench`, `oha`, `deno`, `bench/ssr/node_modules` | `target/http-*` or user `--output` | Local (needs `oha`, `deno`, npm deps for SSR) |
| [Unikernel KVM, hugepages, and CPL3 ring](#unikernel-kvm-hugepages-and-cpl3-ring) | `crates/unikernel-vmm/src/bin/{density,ring,tlb_hugepage}_bench.rs`, `crates/unikernel-ring-kmod/{tests,scripts}/` | Linux x86-64, `/dev/kvm`, THP, optional `offscript_ring.ko` | Stdout or `target/ring-bare-metal/` | Hardware and kernel dependent |
| [Compiler loop, scope, and native-op studies](#compiler-loop-scope-and-native-op-studies) | `bench/{generic-loop,interp-scopes,native-ops}/` | Built `offscript`, `perf`, optional shared page fixture | `target/{generic-loop,interp-scopes,native-ops}/` | Historical/one-off (page/validation scripts need host paths) |
| [External suites and legacy probes](#historical-studies-external-suites-and-legacy-probes) | [scripts/plb-compare.py](../scripts/plb-compare.py), `bench/qjs-wasm/`, `scripts/bench-{zoo,navier,wasmedge}*.py`, `src/bin/{js,navier,profile,wasm-bench}.rs` | External downloads, `bench-tools` feature, optional Bowser checkout or WasmEdge SDK | `target/plb/`, `target/tools/`, `target/{navier,wasmedge,zoo-*}/` | Historical/external data required |

## Regression checks and runtime iteration

### Mechanical performance gate

[scripts/perf-gate.py](../scripts/perf-gate.py) compiles and measures the six Zoo programs under `vendor/javascript-zoo/bench/` plus a string-append linear scaling guard and a minimal program. It reports user-space instructions, wall-clock Zoo scores, compile time, output size, page faults, and peak RSS.

```sh
./scripts/agent-cargo.sh build --bin offscript
python3 scripts/perf-gate.py --offscript target/test262/offscript --reference /path/to/reference/offscript
python3 scripts/perf-gate.py --offscript target/test262/offscript --baseline /path/to/baseline.json
```

Results print to stdout, and `--record FILE` writes a JSON baseline. The default host baseline path mentioned in the script header (`/data/ferro-agents/perf-baseline.json`) is host-specific and not tracked in git.

### Fixed-work runtime iteration loop

[scripts/runtime-loop.sh](../scripts/runtime-loop.sh) builds the CLI or a probe example with the `runtime-loop` or `release` profile through `scripts/agent-cargo.sh rustc` and delegates to [scripts/runtime-loop.py](../scripts/runtime-loop.py) for fixed-work instruction counts and `perf` guest profiling. Supporting helpers are [scripts/runtime-perf-map.c](../scripts/runtime-perf-map.c) (keeps `perf-PID.map` inside the worktree) and [bench/probes/runtime_helper_counts.rs](probes/runtime_helper_counts.rs) (diagnostic runtime entry counters).

```sh
./scripts/runtime-loop.sh --help
```

Inputs are generated from `vendor/javascript-zoo/bench/` and optional `--bench-workloads` recipes under `bench/workloads/`. All generated scripts, caches, logs, and profiles stay in `target/runtime-loop-work/`. The wrapper acquires host build slots under `$OFFSCRIPT_AGENT_ROOT/slots`.

### Correctness reproductions from benchmarks

[bench/repros/README.md](repros/README.md) tracks minimal correctness reproductions extracted from benchmark failures (`legacy-octal-escapes.js`, `proxy-trap-keys.js`, `regexp-match-destructuring.js`). [bench/repros/make-code-load-repro.py](repros/make-code-load-repro.py) extracts `code-load-order-a.js` and `code-load-order-b.js` from `octane-code-load` (fetching it into `target/bench/src/` if missing).

```sh
python3 bench/repros/make-code-load-repro.py target/repros
target/test262/offscript run target/repros/code-load-order-a.js
```

## Language, object, call, GC, and built-in microbenchmarks

These standalone scripts compile or run self-contained micro-loops and subtract zero-iteration controls under `perf stat -e instructions:u` so compilation and startup cancel.

| Harness | Inputs | Concrete invocation | Outputs and notes |
| --- | --- | --- | --- |
| [bench/async/run.py](async/run.py) | 9 scripts in `bench/async/*.js` (`async_call`, `await_*`, `concurrent`, `for_await_*`, `new_promise`, `scheduler`, `then_chain`) | `python3 bench/async/run.py --offscript target/test262/offscript --cpu 14` | Prints instructions and best ms per op to stdout |
| [bench/collections/run.py](collections/run.py) | Generated `Map`/`Set` cases over `int`, `str`, and `obj` keys | `python3 bench/collections/run.py --offscript target/test262/offscript --cpus 8-11 --jobs 2` | Prints instructions per op to stdout (optional `--qjs PATH`) |
| [bench/gc/run.py](gc/run.py) | 9 scripts in `bench/gc/*.js` plus optional `--zoo` | `python3 bench/gc/run.py --offscript target/test262/offscript --gc-heap-mib 8 --cpu 14` | Prints instructions, collections, copied bytes, and heap RSS to stdout |
| [bench/memory/run.py](memory/run.py) | Any JS script paths passed on CLI | `python3 bench/memory/run.py --offscript target/test262/offscript --cpu 14 SCRIPT.js` | Prints peak RSS, anon/file RSS, GC/linear bytes, and instructions |
| [bench/objects/op-costs.py](objects/op-costs.py) | Generated property, call, literal, and array micro-loops | `python3 bench/objects/op-costs.py --offscript target/test262/offscript --node $(command -v node)` | Prints per-op instructions vs V8 jitless (`node --jitless`) |
| [bench/objects/run.sh](objects/run.sh) | Built-in property and constructor cases | `bench/objects/run.sh target/test262/offscript` | Prints instructions per iteration (filter with `ONLY="..."`) |
| [bench/objects/shapes.py](objects/shapes.py) | Generated factory functions with many literal layouts (`--layouts`, `--objects`) | `python3 bench/objects/shapes.py --offscript target/test262/offscript --cpus 8-11` | Prints per-object instructions for `create`, `read`, `write`, `has`, `keys`, `describe`, `delete` |
| [bench/sweep/builtins.py](sweep/builtins.py) | Built-in micro-loop catalog (`list` subcommand) | `SWEEP_NODE=$(command -v node) python3 bench/sweep/builtins.py run --engine offscript=target/test262/offscript --cache target/sweep/cache --engine v8 --out target/sweep/out.jsonl` | Generated scripts in `target/sweep/`, results in `--out`, table via `table` subcommand (default `SWEEP_NODE` and `SWEEP_QJS` point at `/data/ferro-agents/agents/zoo-compare/target/tools`) |
| [bench/arguments-cost.py](arguments-cost.py) and [bench/call-cost.py](call-cost.py) | Generated `.src`/`.driver` fixtures for [bench/probes/interp_props.rs](probes/interp_props.rs) | `./scripts/agent-cargo.sh build --example interp_props` then `python3 bench/call-cost.py target/call-cost` | Writes fixture dir for `target/test262/examples/interp_props` |
| [bench/arguments-census.cjs](arguments-census.cjs) | Existing fixture dir (uses Node's bundled Acorn) | `node bench/arguments-census.cjs FIXTURE_DIR target/arg-census` | Writes counted `.src`/`.driver`/`.check` inputs for `interp_props` |
| [bench/call-cost-trace.py](call-cost-trace.py) | One-iteration and two-iteration dirs from `bench/call-cost.py` | `python3 bench/call-cost-trace.py --help` | Linux amd64 ptrace instruction-histogram diff TSV |

Additional Rust microbenchmark probes built via `./scripts/agent-cargo.sh build --example NAME` include [bench/probes/host_entry.rs](probes/host_entry.rs) (Linux host-entry microbenchmark) and [bench/probes/interp_props.rs](probes/interp_props.rs) (paired `.src`/`.driver` PMU probe). [bench/objects/wrapper-primitives.html](objects/wrapper-primitives.html) is a historical input matrix written for a separate `wrapper_define_cost` probe that is not tracked in this repository.

## Startup, Tier 0, lazy compilation, and Tier 2

### Startup and retained Store instances

The harnesses under `bench/startup/` measure empty-process startup, retained Store creation, and focused Zoo instruction deltas against a precompiled runtime directory.

```sh
./scripts/agent-cargo.sh build --bin offscript --example startup_instances
python3 bench/startup/measure.py --binary target/test262/offscript --runtime DIR --out target/startup-measure --cpu 14
python3 bench/startup/instances.py --probe target/test262/examples/startup_instances --runtime DIR --out target/startup-instances --cpu 14
python3 bench/startup/zoo.py --candidate target/test262/offscript --reference /path/to/ref --candidate-runtime DIR1 --reference-runtime DIR2 --out target/startup-zoo --cpu 14
```

Related Rust probes built with `./scripts/agent-cargo.sh build --example NAME` are [bench/probes/startup_identity.rs](probes/startup_identity.rs), [bench/probes/precompile_startup.rs](probes/precompile_startup.rs), and [bench/probes/link_globals_probe.rs](probes/link_globals_probe.rs).

### Speculative module promotion

[Run the comparison](tier0/speculative.py) on an otherwise idle machine. The
[local server](tier0/speculative.js) exercises numeric arithmetic, a call
through a function argument and several field reads from the same object.

```sh
./scripts/agent-cargo.sh build --bin offscript --features http
python3 bench/tier0/speculative.py target/test262/offscript
```

The driver starts four one-worker servers in sequence with fresh caches. It
toggles `OFFSCRIPT_SPECULATE` off, on, on and off, and uses a low promotion
threshold in both modes. It warms the callee first, verifies the selected
bodies in the compiler trace and checks each sum. The JSON contains nine
samples per route per launch and the combined medians. Each sample times
24 loopback requests with 20,000 iterations per request. The reported time
per iteration includes the loop and its share of HTTP overhead. Use
production framework traffic to measure application throughput and latency.

### Calls, field reads and string building in promoted code

[The server](tier2/promoted.mjs) processes 1,024 orders per request. The
`/chain` handler sums invoice amounts through three small functions.
`/fields` filters orders using several properties. The `/csv` handler
assembles preformatted rows into a 36,312-byte response.

```sh
./scripts/agent-cargo.sh build --features http --bin offscript --bin http-bench
python3 bench/tier2/promoted.py target/test262/offscript
```

[The driver](tier2/promoted.py) uses Node on PATH to produce reference
responses. It starts one Offscript worker per launch with a fresh cache.
It checks all three bodies 560 times, warms each route for 750 ms, then
measures two seconds at 12 connections and checks the body again.
The second pass reverses the launch order. JSON output includes individual
samples and medians for requests per second and p99 latency.

`off` disables the three new passes. The default enables guarded row
assembly. `all` adds general string builders, call chain inlining and
grouped field reads. Use `--modes off chain fields` for separate comparisons.
Use `--modes off late chain` to measure late binding on its own, then
the additional effect of inlining across batches. All three modes disable
grouped field reads and string builders.
See [promoted code](../docs/promoted-code.md) for the switches and limits.
On Linux, add `--server-cpus 6,7 --client-cpus 4,5` to pin the processes
to separate idle cores. Use `--seconds 5` to extend each measurement.

For the optimized Linux build used to evaluate the passes, run the following
from the same checkout. Precompiling the shared runtime leaves the application
on its normal tiered path.

```sh
./scripts/agent-cargo.sh build --bin offscript --features probe-package-layout \
  --config 'profile.test262.inherits="release"' --config profile.test262.lto=false \
  --config profile.test262.codegen-units=128 --config profile.test262.opt-level=3 \
  --config profile.test262.debug-assertions=false --config profile.test262.overflow-checks=false
runtime=$(mktemp -d)
target/test262/offscript precompile --config http --runtime script+host_fetch+node_compat \
  --target baseline --out "$runtime"
OFFSCRIPT_PRECOMPILED_DIR="$runtime" python3 bench/tier2/promoted.py target/test262/offscript \
  --modes off default fields all --server-cpus 6,7 --client-cpus 4,5
```

### Tier 0 interpreter, preparation, and page-load probes

`bench/tier0/` holds 26 Python measurement and analysis scripts paired with `bench/probes/tier0_*.rs`, [bench/probes/visit_tiers.rs](probes/visit_tiers.rs), [bench/probes/page_tiers.rs](probes/page_tiers.rs), [scripts/tier0-profile.py](../scripts/tier0-profile.py) (DWARF `perf` sample attribution to Tier 0 JS), and two standalone reference crates (`bench/tier0/oxc/` for raw Oxc parsing and `bench/tier0/qjs-compile/` for QuickJS-NG compile-only timing). Text files `bench/tier0/*-test262-paths.txt` list historical Test262 path filters.

```sh
./scripts/agent-cargo.sh build --example tier0_steady --example tier0_prepare --example tier0_probe
python3 bench/tier0/steady.py --probe target/test262/examples/tier0_steady --cpu 14 --output target/tier0/steady.json
python3 bench/tier0/measure.py --probe target/test262/examples/tier0_probe --work target/tier0/probe --cpu 14
python3 bench/tier0/eval-source-cache.py --cli target/test262/offscript --work target/tier0/eval-cache --cpu 14
```

Every `bench/tier0/` script writes its private caches and JSON receipts under `--work` or `--out`/`--output`. Several scripts are **historical or require external data** because they expect local unredistributed YouTube page scripts (`/data/ferro-agents/bench/youtube/dom-shim.js` and `base.js`), host CPU lock files, or an external `--handlebars` source. Specifically, [bench/tier0/e2e.py](tier0/e2e.py), [bench/tier0/inline-compare.py](tier0/inline-compare.py), [bench/tier0/units.py](tier0/units.py), and [bench/tier0/background.py](tier0/background.py) target the YouTube page fixtures, while [bench/tier0/eval.py](tier0/eval.py) accepts an optional `--botguard-body` fixture. Self-contained scripts include `measure.py`, `dispatch.py`, `steady.py`, `bootstrap-stress.py`, `eval-source-cache.py`, `memory.py`, `smaps-breakdown.py`, `native-census.py`, `helper-census.py`, `census.py`, `spills.py`, `host-resident-profile.py`, `host-text-profile.py`, `frontend-measure.py`, `load-cost.py`, `prepare-measure.py`, `preparse-measure.py`, `quickjs-compile.py`, `visit-inputs.py`, `visit-loops.py`, and `visit-samples.py`.

### Live Tier 2 promotion and branch guidance

Run [the quote workload](tier2/branch-feedback.mjs) from the repository root.

```sh
OFFSCRIPT_METRICS=1 offscript serve bench/tier2/branch-feedback.mjs --workers 1 --listen 127.0.0.1:3000
```

In a second terminal, request `/fast` until `tier2.specialized_installs` increases
at `/__offscript/metrics`. Then request `/slow` and `/mixed`. Expect response bodies
of `184320`, `147456` and `165888` respectively. Restart the server for each
choice of initial route.

### Lazy compilation, milestones, and frontend/cache probes

- Lazy linked replay and promotion ([scripts/bench-lazy-linked.py](../scripts/bench-lazy-linked.py), [scripts/bench-lazy-promotion.py](../scripts/bench-lazy-promotion.py), [scripts/lazy-eager-list.py](../scripts/lazy-eager-list.py)) drive [bench/probes/lazy_linked.rs](probes/lazy_linked.rs) and [bench/probes/lazy_promotion.rs](probes/lazy_promotion.rs) on assembled workloads or script manifests and write JSON receipts to `--output`.
- Externally observed execution milestones ([scripts/lazy-milestones.py](../scripts/lazy-milestones.py), [scripts/lazy-milestones-check.py](../scripts/lazy-milestones-check.py), and `bench/milestones/`) freeze classic scripts and measure milestones against a QuickJS control (`bench/milestones/qjs-classic-control.py`). Its default `--fixture-shim` points to `$OFFSCRIPT_AGENT_ROOT/bench/youtube/dom-shim.js`, making page replays **dependent on external data**.
- Compiler frontend and native-cache reuse probes pair [scripts/parallel-frontend-measure.py](../scripts/parallel-frontend-measure.py), [scripts/rename-reuse-probe.py](../scripts/rename-reuse-probe.py), [scripts/wasmtime-cache-probe.py](../scripts/wasmtime-cache-probe.py), and [scripts/prepare-independent-corpus.py](../scripts/prepare-independent-corpus.py) with [bench/probes/frontend_probe.rs](probes/frontend_probe.rs), [bench/probes/frontend_layout_probe.rs](probes/frontend_layout_probe.rs), [bench/probes/unit_reuse_probe.rs](probes/unit_reuse_probe.rs), [bench/probes/native_probe.rs](probes/native_probe.rs), [bench/probes/call_run_probe.rs](probes/call_run_probe.rs), and [scripts/native-allocator-probe.c](../scripts/native-allocator-probe.c). Build examples via `./scripts/agent-cargo.sh build --example NAME` and pass `--out` inside `target/`.

## Web Platform and WebAssembly harnesses

[docs/web-platform.md](../docs/web-platform.md) documents the browser-free WPT conformance selections under `bench/web/` (`bench/web/web-platform/fetch-wpt.py`, `conformance.py`, `web-crypto/wpt.py`, `web-fetch/wpt.py`, `web-assembly/wpt.py`). Beyond WPT conformance, `bench/web/` contains per-API instruction and memory microbenchmarks.

| Directory | Microbenchmark and measurement scripts | Notes on prerequisites, inputs, and outputs |
| --- | --- | --- |
| [bench/web/typedarray/](web/typedarray/README.md) | `measure.py`, 7 JS kernels (`f64`, `i32`, `u8`, `stencil`, `image`, `gather`, `navier`), `mixed-copy.mjs` | Self-contained (`python3 bench/web/typedarray/measure.py --cli new=target/test262/offscript`). Prints instruction counts to stdout. |
| `bench/web/console/` | `calls.py` | Paired console call instruction counts (`--baseline`, `--candidate`, `--out`). Optional `--node` uses a **hardcoded Nix Node 24 path**. |
| `bench/web/text-codec/` | `measure.py`, `fixed.py`, `presence.py` | `measure.py` writes to `target/text-codec/bench` and hardcodes Nix Node 24. `presence.py` defaults `--page` to `/data/ferro-agents/shared-bench/page.js` (**external host fixture**). |
| `bench/web/web-assembly/` | `call-matrix.py`, `import-matrix.py`, `memory-io.py`, `buffer-access.py`, `async.py`, `code-size.py`, `compile-profile.py`, `profile.py`, `trace-call.py`, `presence.py`, `option-presence.py`, `fixtures.py` | Companion orchestrator [scripts/bench-web-assembly.py](../scripts/bench-web-assembly.py) and probes `bench/probes/web_assembly_{floor,metadata,presence,trace_cli,wpt}.rs`, `bench/probes/wasm_jspi_memory.rs`, `bench/probes/wasm_runtime_split.rs`. Several matrix scripts hardcode Nix Node 24, and `presence.py` defaults to `/data/ferro-agents/shared-bench/page.js`. All outputs stay under `--out` or `target/web-assembly-*`. |
| `bench/web/web-builtins/` | `base64.py`, `clone.py`, `modes.py`, `presence.py`, `names-policy.py`, `standalone-size.py` | `base64.py` and `clone.py` hardcode Nix Node 24. `presence.py`, `names-policy.py`, and `standalone-size.py` reference `/data/ferro-agents/shared-bench/{page.js,wl}` (**external host fixtures**). Archived snapshots sit in `names-policy-results/` and `standalone-size-results/`. |
| `bench/web/web-compress/` | `measure.py`, `memory.py`, `interop.py`, `verify-large.py`, `report.py`, `fetch-wpt.py`, `wpt.py` | Writes to `target/web-compress/`. `measure.py`, `memory.py`, and `interop.py` hardcode Nix Node 24. |
| `bench/web/web-crypto/` | `throughput.py`, `gcm-throughput.py`, `fetch-wpt.py`, `wpt.py` | Also [bench/probes/web_crypto_memory.rs](probes/web_crypto_memory.rs) for runtime memory phases. Writes to `target/web-crypto/`. Throughput scripts hardcode Nix Node 24. |
| `bench/web/web-fetch/` | `bench.py`, 10 JS workloads (`blob`, `fetch-*`, `headers`, `json-*`, `multipart`, `request`, `response-text`, `retained-responses`), `wpt.py` | Also [bench/probes/host_fetch_startup_probe.rs](probes/host_fetch_startup_probe.rs). `bench.py` hardcodes Nix Node 24. |
| `bench/web/web-global/` | `roundtrip.py`, `wpt.py` | Timer and `MessageChannel` round-trip instructions (`--kind`, `--out`). Hardcodes Nix Node 24. |
| `bench/web/web-streams/` | `throughput.py`, `regressions.py`, `wpt.py` | Writes to `target/web-streams/`. `throughput.py` hardcodes Nix Node 24. |
| `bench/web/web-url/` | `operations.py`, `conformance.py`, `pattern.py`, `wpt.py` | Writes to `target/web-url/`. `operations.py`, `conformance.py`, and `pattern.py` hardcode Nix Node 24. |
| `bench/web/web-platform/` | `empty.py`, `wasm-counts.py`, `fetch-wpt.py`, `conformance.py` | `empty.py` measures alternating empty-script startup into `target/web-platform/empty`. `wasm-counts.py` inspects core Wasm entity counts. |

Many scripts under `bench/web/` are **historical development harnesses** whose Node comparison binary is pinned to `/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node`. On another host, they require updating that path or passing `--node` where the script exposes the flag.

### Direct calls to a Wasm library

This measures a loop with three imported calls per iteration. Use Linux with
`perf` access, Clang with the wasm32 target, and `wasm-ld`. Build the CLI as
above, then run this from the repository root. Set `CPU` to a quiet core.

```sh
(
set -eu
cli="$PWD/target/test262/offscript"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
export OFFSCRIPT_CACHE_DIR="$work/cache"
cat > math.c <<'C'
int add(int a, int b) { return a + b; }
int inc(int a) { return a + 1; }
double mul(double a, double b) { return a * b; }
long long twice(long long x) { return x * 2; }
C
clang --target=wasm32-unknown-unknown -nostdlib -O3 -c math.c -o math.o
wasm-ld --no-entry --export=add --export=inc --export=mul --export=twice math.o -o math.wasm
cat > hot.ts <<'TS'
import { add, inc, mul } from "./math.wasm";
function test(n: number) {
  let x = 0, y = 0;
  for (let i = 0; i < n; i++) {
    x = inc(x);
    y += mul(0.5, add(i, 1));
  }
  return x + y;
}
console.log(test(100000));
TS
for mode in 1 0; do
  for n in 10000 310000; do
    sed "s/test(100000)/test($n)/" hot.ts > loop.ts
    OFFSCRIPT_DIRECT_CALLS=$mode "$cli" compile loop.ts -o "run-$mode-$n"
    "./run-$mode-$n"
  done
done
for mode in 1 0 0 1 1 0; do
  for n in 10000 310000; do
    perf stat -e instructions:u -o "$n.txt" -x, -- taskset -c "${CPU:-2}" "./run-$mode-$n"
  done
  awk -F, -v mode="$mode" '
    $1 ~ /^[0-9]+$/ && $3 == "instructions:u" { counts[++n] = $1 }
    END { if (n != 2) exit 1; print mode, (counts[2]-counts[1])/300000 }
  ' 10000.txt 310000.txt
done
)
```

Check for `25012500` and `24025387500` in both modes. Take the median of
the three instruction counts per iteration for each mode. Mode 1 enables
direct calls and mode 0 uses the generic path. Subtracting the shorter run
removes most startup costs. The counts include the loop and arithmetic.

## Intl sizing, cold start, and formatting

- **ICU4X code and data sizing** uses [bench/intl/measure.py](intl/measure.py), [bench/intl/cargo.sh](intl/cargo.sh), three `wasm32` probe crates (`bench/intl/probe/`, `bench/intl/probe-locale/`, `bench/intl/probe-segmenter/`), a prototype host (`bench/intl/host/`), and native analysis binaries (`bench/intl/tools/` for `wasm-sizes`, `wasm-reach`, and `subset-data`). It requires an offline crates.io registry cache containing the pinned `icu_*_data` crates and the `wasm32-unknown-unknown` target, writes work files to `target/intl-measure/`, and updates `bench/intl/results/*.json`.
- **Cold first-use and Cranelift phases** live in `bench/intl/cold/` (`first-use.py`, `memory.py`, `compile-phases.py`, `prepare-decode-probe.py`) paired with [bench/probes/intl_guest_probe.rs](probes/intl_guest_probe.rs). Run them with a built `offscript` CLI and `--out` under `target/`.
- **Number styles and parts** live in `bench/intl/number-styles/` (`measure.py`, `memory.py`, `large-parts.py`, `coverage.py`, JS probes, and archived `*.json` snapshots) and `bench/intl/parts/` (`measure.py`, `memory.py`, `cold-engine.py`, `presence.py`, `sizes.py`, `smoke.py`, `dictionaries-smoke.py`, `sweep.py`, and archived `*.json` snapshots).

```sh
./scripts/agent-cargo.sh build --bin offscript
python3 bench/intl/cold/first-use.py target/test262/offscript --out target/intl/cold-first-use.json
python3 bench/intl/number-styles/measure.py target/test262/offscript --out target/intl/number-styles.json
python3 bench/intl/parts/measure.py target/test262/offscript --out target/intl/parts.json
```

Three Intl scripts require **external data or host-specific paths**. `bench/intl/number-styles/coverage.py` needs a downloaded CLDR JSON archive (`--archive`, defaulting to `~/.cache/offscript/cldr-*-json-full.zip`), `bench/intl/parts/presence.py` defaults to `/data/ferro-agents/shared-bench/page.js`, and `bench/intl/parts/sweep.py` plus `dictionaries-smoke.py` hardcode a Nix Node path.

## Development HTTP, SSR renderer, and memory profiling

Beyond the headline loopback HTTP and SSR comparison in [docs/benchmarks.md](../docs/benchmarks.md), the repository tracks focused HTTP transport, SSR renderer, and memory attribution harnesses. See [HTTP startup and workers](../docs/http-runtime.md).

- **Isolated Preact SSR renderer** ([bench/ssr/renderer.py](ssr/renderer.py)) measures warm Preact rendering instructions without TCP or compilation. It requires installing npm dependencies in `bench/ssr/` first (`bench/ssr/package.json`) and prints medians to stdout.

```sh
./scripts/agent-cargo.sh build --bin offscript
python3 bench/ssr/renderer.py target/test262/offscript --cpu 14 --rounds 3
```

- **Development HTTP matrices** use [src/bin/http-bench.rs](../src/bin/http-bench.rs) (loopback HTTP/1.1 load generator) and `offscript-http` (`src/bin/http.rs`) across `bench/http/*.js`. The drivers are [scripts/bench-http.py](../scripts/bench-http.py) (baseline against Deno), [scripts/bench-http-catalog.py](../scripts/bench-http-catalog.py), [scripts/bench-http-catalog-soak.py](../scripts/bench-http-catalog-soak.py), [scripts/bench-http-gateway.py](../scripts/bench-http-gateway.py), [scripts/bench-http-workloads.py](../scripts/bench-http-workloads.py), and [scripts/bench-http-heaps.py](../scripts/bench-http-heaps.py) (initial GC heap sweep). Most require `oha` and `deno` on `PATH`, default `--server` to `target/release/offscript-http` (override with `--server target/test262/offscript-http`), and write JSON reports under `target/http-*` or `--output`.
- **HTTP CPU and memory profiling** uses [scripts/profile-http-catalog.py](../scripts/profile-http-catalog.py) (needs `wasm-tools` and `--features bench-tools` `profile` binary), [scripts/profile-http-gateway.py](../scripts/profile-http-gateway.py), [scripts/profile-http-memory.py](../scripts/profile-http-memory.py), [scripts/profile-http-memory-matrix.py](../scripts/profile-http-memory-matrix.py), [scripts/diagnose-http-memory.py](../scripts/diagnose-http-memory.py), shared accounting module [scripts/http_memory.py](../scripts/http_memory.py), and unit check [scripts/test-http-memory-profile.py](../scripts/test-http-memory-profile.py). Memory allocation attribution requires building `offscript-http` with `--features http-memory-diagnostics`.

## Unikernel KVM, hugepages, and CPL3 ring

Linux x86-64 unikernel benchmarks live in `crates/unikernel-vmm` and `crates/unikernel-ring-kmod`. They require `/dev/kvm` (or a loaded `offscript_ring.ko` module for ring runs) and sufficient `vm.max_map_count` and open-file limits for large VM counts.

- **Multi-VM density, CoW footprint, and reclaim** ([crates/unikernel-vmm/src/bin/density_bench.rs](../crates/unikernel-vmm/src/bin/density_bench.rs)) forks per-core worker processes over shared Slot 0 and L0/L1 `memfd` templates.
- **Stage-2 2 MiB hugepage ablation** ([crates/unikernel-vmm/src/bin/tlb_hugepage_bench.rs](../crates/unikernel-vmm/src/bin/tlb_hugepage_bench.rs)) runs four interleaved THP and CoW arms on cold bursts, round-robin VMs, and one-shot calls.
- **KVM vs CPL3 ring backend** ([crates/unikernel-vmm/src/bin/ring_bench.rs](../crates/unikernel-vmm/src/bin/ring_bench.rs)) compares `KvmBackend` and `/dev/offscript-ring` across JS GC stress, Wasm GC card stress, and warm request loops. The companion C microbenchmark ([crates/unikernel-ring-kmod/tests/ring_vs_kvm_bench.c](../crates/unikernel-ring-kmod/tests/ring_vs_kvm_bench.c)) and shell orchestrators ([crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh](../crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh) and [http-backend-bench.sh](../crates/unikernel-ring-kmod/scripts/http-backend-bench.sh)) build via `make` in `crates/unikernel-ring-kmod/` and log to `target/ring-bare-metal/`.

```sh
./scripts/agent-cargo.sh build --manifest-path crates/unikernel-vmm/Cargo.toml --bin density_bench --bin tlb_hugepage_bench --bin ring_bench
./scripts/agent-cargo.sh run --manifest-path crates/unikernel-vmm/Cargo.toml --bin density_bench -- 100 4 4
./scripts/agent-cargo.sh run --manifest-path crates/unikernel-vmm/Cargo.toml --bin tlb_hugepage_bench -- 48 64 12 3
```

## Historical studies, external suites, and legacy probes

### Compiler loop, scope, and native-op studies

Three directories preserve historical compiler ablation studies with private-cache measurement, ptrace auditing, artifact sizing, and report generation.

- `bench/generic-loop/` (`generate.py`, `measure.py`, `compile.py`, `gc.py`, `memory.py`, `artifacts.py`, `validate.py`, `trace.py`, `audit.py`, `report.py`) generates UTF-8 encoder and loop drivers into `target/generic-loop/drivers` and measures them into `target/generic-loop/`. `validate.py` hardcodes a Nix Node 24 path.
- `bench/interp-scopes/` (`measure.py`, `page.py`, `sweep.py`, `checks.py`, `cache-check.py`, `emission.py`, `integration.py`, `promotion.py`, `trace.py`, `report.py`, `pack.py`) compares interpreter block-scope layouts under `target/interp-scopes/`. `page.py` and `sweep.py` require `/data/ferro-agents/shared-bench/page.js` (**external host fixture**).
- `bench/native-ops/` (`generate.py`, `measure.py`, `ab.py`, `compile.py`, `native_compile.py`, `gc.py`, `artifacts.py`, `check.py`, `page.py`, `trace.py`, `report.py`, `summarize.py`) runs A/B native-op masks under `target/native-ops/`. `page.py` requires `/data/ferro-agents/shared-bench/page.js` (**external host fixture**).

### Programming Language Benchmarks (PLB)

[scripts/plb-compare.py](../scripts/plb-compare.py) compares Offscript native TypeScript and JS modes against Deno, Node, Bun, QuickJS-NG, Hermes V1, and V8 jitless using checksummed upstream PLB sources and [scripts/plb-published.json](../scripts/plb-published.json) (unit tests in [scripts/test-plb-compare.py](../scripts/test-plb-compare.py)). Local adaptations sit in [bench/plb/binarytrees-native.ts](plb/binarytrees-native.ts) and [bench/plb/numeric-hints.ts](plb/numeric-hints.ts).

```sh
python3 scripts/plb-compare.py tools
python3 scripts/plb-compare.py run --offscript target/test262/offscript --spawnrss /path/to/spawnrss --cpu 14 --output target/plb/binarytrees.json
python3 scripts/plb-compare.py report target/plb/binarytrees.json
```

Reproduction **requires external downloads** (`tools` fetches pinned sources and reference binaries into `target/plb/`) plus an external `spawnrss` helper binary (defaulting to `$OFFSCRIPT_AGENT_ROOT/tools/spawnrss`).

### Developer-only QuickJS-Wasm host

[bench/qjs-wasm/build.sh](qjs-wasm/build.sh) compiles QuickJS-NG with [bench/qjs-wasm/runtime.c](qjs-wasm/runtime.c) to `target/tools/quickjs-wasm/quickjs.wasm` for [src/bin/qjs-wasm-host.rs](../src/bin/qjs-wasm-host.rs) (`--features bench-tools`). It **requires an external Bowser checkout** (`$BOWSER_DIR`, default `/data/src/github.com/jeromegn/bowser`), `clang` with `wasm32`, and `wasm-ld`.

### Legacy Navier, Zoo, and WasmEdge probes

Older iteration harnesses and single-workload probes rely on the `--features bench-tools` legacy binaries (`js`, `navier`, `profile`, `wasm-bench` under `src/bin/`) and library helpers ([src/benchmark.rs](../src/benchmark.rs), tested by [tests/benchmark.rs](../tests/benchmark.rs)).

- Legacy Zoo and Navier scripts ([scripts/bench-zoo-generalization.py](../scripts/bench-zoo-generalization.py), [scripts/bench-zoo-navier.py](../scripts/bench-zoo-navier.py), [scripts/bench-zoo-cli.py](../scripts/bench-zoo-cli.py), [scripts/bench-navier-short.py](../scripts/bench-navier-short.py), [scripts/probe-zoo-navier.py](../scripts/probe-zoo-navier.py), [scripts/profile-zoo-navier.py](../scripts/profile-zoo-navier.py)) drive `vendor/javascript-zoo/bench/` and write under `target/zoo-*` and `target/navier-*`. Helper runners are `scripts/{deno-bench,quickjs-bench,navier-bench,navier-wasm-deno,zoo-deno}.mjs`.
- Alternative Wasm engine comparison ([scripts/bench-wasmedge.py](../scripts/bench-wasmedge.py) and [scripts/navier-wasmedge.c](../scripts/navier-wasmedge.c)) runs a prebuilt Navier Wasm module from `target/navier` on WasmEdge and writes to `target/wasmedge`. It **requires an external WasmEdge SDK** under `target/tools/wasmedge-*` or `--sdk`.
- Supporting capture and plotting utilities are [scripts/fetch-lazy-youtube.py](../scripts/fetch-lazy-youtube.py) (fetches live YouTube classic scripts outside git into `/tmp/offscript-lazy-youtube`) and [scripts/render-benchmark-charts.py](../scripts/render-benchmark-charts.py) (renders historical data embedded in the script to `target/bench/charts/`).
