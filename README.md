# Offscript

**Offscript is an ES2025+ JavaScript and TypeScript 7 ([`tsrs`](https://github.com/oxc-project/tsrs))
compiler and runtime targeting WebAssembly GC on [Wasmtime](https://wasmtime.dev/) 50
— no V8, Node.js, or external JS engine at compile time or run time.**

Built with [Oxc](https://oxc.rs/), Offscript compiles scripts and ES module
graphs ahead of time to Wasm GC, with a Tier-0 interpreter and background native
promotion for `eval`/`Function`, built-in [Web Platform APIs](docs/web-platform.md),
an opt-in capability-sandboxed [Node.js compatibility layer](docs/node-compat.md)
(`--node-compat`, 46 built-in modules), HTTP serving (`offscript serve`), and
single-file standalone binary compilation (`compile --standalone`).

**Standard ECMAScript conformance: 99.89% of Test262** (`core` + `annexB`,
91,595 / 91,698 variants; [details](#test262)).

> **Status:** pre-1.0. `--lazy`, `--tiered`, `--node-compat`, and the
> [native TypeScript subset](#experimental-native-typescript-subset) are
> **experimental**.

## Documentation

| Guide | Covers |
| --- | --- |
| [`docs/web-platform.md`](docs/web-platform.md) | Web Platform APIs, `--web-linking`, `Intl`/`Temporal`/`WebAssembly`, WPT coverage, embedder hooks |
| [`docs/node-compat.md`](docs/node-compat.md) | Sandboxed Node.js layer (`--node-compat`), 46 built-ins, `Host` hooks, verified npm packages |
| [`docs/benchmarks.md`](docs/benchmarks.md) | JavaScript Zoo, Node.js (JIT and `--jitless`), QuickJS, and Hermes benchmarks |
| [`docs/security.md`](docs/security.md) | Host surface, capability lockdown, DoS/resource controls, cache/artifact trust boundaries |
| [`docs/native-typescript.md`](docs/native-typescript.md) | Experimental native TypeScript subset, Wasm GC lowering, scalar replacement, `offscript compare` |

## Platform support

| Platform | Status |
| --- | --- |
| Linux `x86_64` | Supported |
| Linux `aarch64` | Supported |
| macOS `aarch64` (Apple Silicon) | Supported |
| Windows | *Coming soon* |

`WebAssembly` JSPI (`WebAssembly.Suspending` / `WebAssembly.promising`) is
enabled on `x86_64` Unix; `aarch64` provides the standard `WebAssembly` JS API
without JSPI stack switching.

## Quickstart

### Install & build

Pre-built single-file binaries (`offscript-VERSION-TARGET.tar.gz` + `.sha256`,
~0.1 s cold start, HTTP server included) are on GitHub Releases. To build from
source using the pinned Rust 1.99.0 toolchain (`rust-toolchain.toml`):

```sh
./scripts/build-release.sh                                                   # two-stage release (features=http; override via OFFSCRIPT_RELEASE_FEATURES)
./scripts/cargo.sh build --locked --release --features http --bin offscript  # plain release build
```

| Cargo feature | Default | Purpose |
| --- | :---: | --- |
| `jemalloc` | yes | jemalloc native allocator (`--no-default-features` uses system allocator) |
| `web-crypto` | yes | Pure-Rust Web Crypto (`crypto.subtle`) host services |
| `web-compression` | yes | Pure-Rust `CompressionStream` / `DecompressionStream` (gzip, deflate, deflate-raw, brotli) |
| `node-sqlite` | yes | Sandboxed `node:sqlite` over a virtual VFS (never touches host disk) |
| `http` | no | `offscript serve` and `compile --runtime http` |
| `intl-all-locales` | no | Full locale `Intl` data instead of the default set |
| `intl-segmenter-dictionaries` | no | `Intl.Segmenter` word dictionaries and LSTM models (~4 MB) |

### Run

```sh
offscript run app.js                                 # classic JS (or ES module graph for .mjs / --module)
offscript run --mode js app.ts                       # TypeScript applications (TS7 checked -> JS backend)
offscript run --node-compat server.mjs               # Node.js compat (experimental); combine with --mode js for .ts
offscript run --node-compat cli.mjs -- --port 8080   # script args forwarded to process.argv
offscript run vendor.js app.js --inline bootstrap.js # multi-script page sharing one global scope
```

Useful `run` flags: `--gc-heap-mib N` (initial GC heap, default 16 MiB; grows),
`--fuel N`, `--max-call-depth N` (default 1000; throws catchable `RangeError`),
`--microtask-budget N`, `--link whole|runtime`, `--no-type-hints`, `--lazy`,
`--tiered`.

### Compile AOT & standalone binaries

```sh
offscript compile --standalone app.js -o ./app                               # single native executable
offscript compile --standalone --mode js --node-compat cli.ts -o ./my-cli    # forwards CLI args to process.argv
offscript compile --standalone --runtime http server.js -o ./my-server       # accepts --listen and --workers
offscript compile --standalone app.js --target linux-aarch64 --runner ./offscript-aarch64 -o ./app-arm64
offscript compile app.js -o app.wasm && offscript run app.wasm               # portable Offscript Wasm artifact
```

`--standalone` embeds Wasmtime, precompiled `.cwasm` for `--target`
(`baseline`, `x86-64-v2`, `x86-64-v3`, `native`, or `linux-x86_64`,
`linux-aarch64`, `macos-aarch64` with `--runner`), and a compressed `.wasm`
fallback. Without `--standalone`, `compile` also accepts `--link runtime`,
`--web-linking names|conservative|all` ([details](docs/web-platform.md#web-linking)),
and `--embed-source` (for `Function.prototype.toString`).

### Serve HTTP & REPL

HTTP serving requires `--features http` (included in release binaries):

```js
// hello.js
export default {
  fetch(request) {
    return new Response(`Hello from ${new URL(request.url).pathname}`);
  },
};
```

Service Worker `addEventListener("fetch", event => event.respondWith(...))` and
legacy `serve(handler)` are also supported.

```sh
offscript serve hello.js --listen 127.0.0.1:8000 --workers 4   # also: --mode js api.ts, or compile --runtime http + serve app.wasm
offscript repl                                                 # persistent JS REPL (--lang ts --mode js for TypeScript)
```

`serve` also accepts `--timeout-ms`, `--max-requests`, `--gc-heap-mib` (default
2 MiB/worker), `--gc-target-percent`, `--gc-idle-ms`, and `--memory-details`.
Run `offscript --help` for all commands and flags.

## Execution modes

| Input | Frontend | Backend & execution |
| --- | --- | --- |
| `.js`, `.mjs` | Oxc | Generic Wasm GC backend for ES2025+ scripts and ES modules (cycles, top-level `await`, `import()`, JSON modules) |
| `.ts --mode js` | TypeScript 7 (`tsrs`) | Generic Wasm GC backend; types become guarded hints (`--no-type-hints` disables). Multi-file imports. |
| `eval` / `Function` | Oxc | Tier-0 interpreter with background native promotion for hot functions |
| `.wasm` | — | Precompiled Offscript artifact, executed directly |
| `.ts` (`--mode native`) | Experimental native subset | Unboxed `f64`, GC structs/arrays, scalar replacement; single file ([details](#experimental-native-typescript-subset)) |

JS-mode programs link against a per-build runtime and unit cache in
`~/.cache/offscript` (or `$OFFSCRIPT_CACHE_DIR` / `$XDG_CACHE_HOME/offscript`),
so unchanged scripts skip recompilation.

## Web Platform & Node.js compatibility

- **Web Platform** ([`docs/web-platform.md`](docs/web-platform.md)): built into
  the Wasm GC runtime (no JS polyfills) with lazy globals and dead-group
  stripping — `fetch`/`Request`/`Response`/`Headers`/`FormData`/`Blob`/`File`,
  WHATWG Streams + `CompressionStream`/`DecompressionStream`, pure-Rust Web
  Crypto, `URL`/`URLPattern`, `TextEncoder`/`TextDecoder`, `structuredClone`,
  timers/events/`AbortController`/`MessageChannel`/`performance`, `Intl`
  (ICU4X), `Temporal`, and `WebAssembly`.
- **Node.js compat** (`--node-compat`, [`docs/node-compat.md`](docs/node-compat.md)):
  opt-in, zero overhead when off, **deny by default** via
  `offscript::embedding::Host`. Adds 6 globals (`Buffer`, `process`,
  `setImmediate`, `clearImmediate`, `global`, `WebSocket`), 46 `node:*`/bare
  built-ins (`node:http`, pure-Rust `node:crypto`/`node:zlib`, virtual
  `node:fs`/`node:net`/`node:tls` with STARTTLS, diskless `node:sqlite`,
  preopen-jailed `node:wasi`, `createRequire`), and verifies 169 unmodified npm
  packages (React 19 / Vue 3 SSR, Hono, Express, Fastify, Drizzle, `pg`,
  `ioredis`, Stripe, OpenAI, Anthropic, `jose`, `@resvg/resvg-wasm`). See
  [`docs/security.md`](docs/security.md) for the sandbox model.

## Embedding in Rust

```rust
use offscript::RunOptions;

fn main() -> anyhow::Result<()> {
    let artifact = offscript::compile_javascript("console.log([1, 2, 3].map(x => x * 2).join());")?;
    let output = offscript::run_program(&artifact.wasm, RunOptions::default())?;
    assert_eq!(output, "2,4,6\n");
    Ok(())
}
```

Pass `JavascriptOptions { node_compat: true, ..Default::default() }` to
`compile_javascript_with_options` for Node.js compatibility (`offscript::NODE_COMPAT_DTS`
exports its `.d.ts`), or type-check TypeScript first with
`checked_javascript_with_hints` and `compile_javascript_with_hints`. Custom
Wasmtime embedders implement `offscript::embedding::Host` and call
`offscript::embedding::link` to gate capabilities ([Web hooks](docs/web-platform.md#embedder-hooks),
[Node hooks](docs/node-compat.md#embedding-host-integration)).

## Experimental: Native TypeScript subset

> **Experimental.** For general TypeScript applications, use
> `offscript run --mode js app.ts`.

Running `offscript run kernel.ts` (or passing `--mode native`) invokes an
experimental native compiler for a small, strictly proven single-file numeric
and record subset of TypeScript. It lowers type-checked code directly to unboxed
`f64`, native Wasm GC `struct`/`array` types, and scalar-replaced locals with
zero dynamic object overhead, rejecting unsupported TypeScript constructs at
compile time rather than silently falling back ([`docs/native-typescript.md`](docs/native-typescript.md)).

The longer-term direction is hybrid compilation — compiling statically proven
hot paths natively while dynamic TypeScript runs seamlessly on the general
engine. Today, `--mode js` already feeds TypeScript 7 types into the JS backend
as runtime-guarded hints.

## Conformance & benchmarks

### Test262

| Selection | Files | Passing variants | Pass rate |
| --- | ---: | ---: | ---: |
| **Standard ECMAScript** (`core` + `annexB`) | 47,792 | **91,595 / 91,698** | **99.89%** |
| All six scopes (+ `intl402`, `staging`, `harness`, `proposals`) | 53,616 | 96,875 / 102,994 | 94.1% |

Only 103 non-passing variants in the standard suite. Recorded 2026-11-05 and
2026-11-08 in [`tests/test262-progress/`](tests/test262-progress/)
([`docs/test262-progress.svg`](docs/test262-progress.svg) charts earlier
checkpoints).

### Benchmarks

Same-window full-engine comparisons on identical inputs against QuickJS
(`2026-06-04`), Hermes (`v0.13.0`), Node.js 26 `--jitless`, and Node.js 26 (V8
JIT), plus the 49-workload suite ([`docs/benchmarks.md`](docs/benchmarks.md),
[`bench/RESULTS.md`](bench/RESULTS.md)):

- **JavaScript Zoo / Octane (13 benchmarks, geomean):** **2.07×** QuickJS,
  **1.73×** Hermes, and **1.20×** Node `--jitless` (`0.087×` full V8 JIT).
- **App & tooling JS (17 workloads, geomean time/iter):** `0.36×` QuickJS
  (2.8× faster), `0.49×` Hermes, and `0.86×` Node `--jitless` at **0.83×** Node's
  peak RSS (`3.02×` slower than V8 JIT overall; ahead of V8 JIT on `app-json`
  and `tooling-marked`). Across all 49 workloads: `1.01×` QuickJS-NG
  instructions.
- **HTTP server & `--node-compat` vs. Node.js 26:** Real TCP HTTP/1.1 (`GET
  /fixed`, `c=128`): **35 → 38 MiB** RSS (`70k req/s`, p50 `1.74 ms`, p99
  `2.82 ms`, max **`25.7 ms`**) on 1 worker vs. Node `78 → 94 MiB` (`124k req/s`,
  `0.99 / 1.60 / 32.5 ms`), and **41 → 49 MiB** (`186k req/s`) on 4 workers vs.
  Node `cluster` `320 → 400 MiB` (`284k req/s`, **~8× less RAM**). On identical
  `node:*` code, `--node-compat` leads Node 26 on middleware +
  `AsyncLocalStorage` + HMAC + gzip (**`7.1k` vs. `5.8k req/s`**, p99 **`7.4`
  vs. `15.1 ms`**, **`78` vs. `151 MiB`**) and grows only **`+6.3 MiB`**
  (`93 → 99 MiB`, p99 `35.1 ms`) from 500 to 5,000 soak requests vs. Node
  **`+52.6 MiB`** (`118 → 171 MiB`, p99 `45.2 ms`).
- **Startup & standalone:** `compile --standalone` binaries start in **7.5 ms**
  at **24.7 MiB** peak RSS when cached (**26 ms / 25.4 MiB** cacheless `memfd`),
  vs. 19–22 ms / 42–45 MiB for Node.js and 2.2 ms / 3.1 MiB for QuickJS.

**Tradeoffs:** ~24 MiB empty-script RSS floor in release builds (vs. 3–4 MiB
QuickJS/Hermes) from Wasmtime + GC heap; first-run AOT compile cost (amortized
by `~/.cache/offscript`, precompiled runtimes, and `compile --standalone`);
optimizing JITs (V8 Maglev/TurboFan) still lead by 3–11× on polymorphic JS and
RegExp; `--lazy`, `--tiered`, `--node-compat`, and native TypeScript mode remain
experimental.

## Acknowledgments

Offscript would not exist without **Piotr Sarnacki
([@drogus](https://github.com/drogus))**: his
[JAWSM](https://github.com/drogus/jawsm) JS-to-Wasm-GC compiler inspired
Offscript, and its runtime plus [Tarnik](https://github.com/drogus/tarnik)
provided the original foundations of `crates/wasm-runtime` and `crates/wasm-ir`.

Built with [Oxc](https://github.com/oxc-project/oxc) &
[`tsrs`](https://github.com/oxc-project/tsrs),
[Wasmtime & Cranelift](https://github.com/bytecodealliance/wasmtime),
[ICU4X](https://github.com/unicode-org/icu4x), and
[`temporal_rs`](https://github.com/boa-dev/temporal). Full third-party
attributions are in [`NOTICE`](NOTICE).

## License

Dual-licensed under **MIT** ([`LICENSE-MIT`](LICENSE-MIT)) or **Apache-2.0**
([`LICENSE-APACHE`](LICENSE-APACHE)) (`MIT OR Apache-2.0`). Components derived
from Apache-2.0 works (including JAWSM- and Tarnik-derived crates) remain under
Apache-2.0; see [`NOTICE`](NOTICE). Contributions are dual-licensed as above
unless explicitly stated otherwise.
