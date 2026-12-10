# Offscript

**Offscript compiles TypeScript and JavaScript directly to WebAssembly GC and
runs it on [Wasmtime](https://wasmtime.dev/) 50 — no V8, Node.js, or external
JS engine at compile time or run time.**

Two compilers behind one CLI:

- **Strict native TypeScript** (default for `.ts`): lowers type-checked code to
  unboxed `f64`, native Wasm GC structs/arrays, and scalar-replaced locals with
  no dynamic object model in hot paths ([guide](docs/native-typescript.md)).
- **Full ES2025+ JavaScript engine** (`.js`, `.mjs`, and `.ts --mode js`):
  [Oxc](https://oxc.rs/) parser, TypeScript 7 checker
  ([`tsrs`](https://github.com/oxc-project/tsrs)), Tier-0 interpreter for
  `eval`/`Function` with background native promotion, cached multi-script pages,
  built-in [Web Platform APIs](docs/web-platform.md), and an opt-in,
  capability-sandboxed [Node.js compatibility layer](docs/node-compat.md)
  (`--node-compat`, 46 built-in modules).

**Standard ECMAScript conformance: 99.89% of Test262** (`core` + `annexB`,
91,595 / 91,698 variants; [details](#test262)).

> **Status:** pre-1.0. `--lazy`, `--tiered`, and `--node-compat` are
> **experimental**.

## Documentation

| Guide | Covers |
| --- | --- |
| [`docs/native-typescript.md`](docs/native-typescript.md) | Strict native TypeScript subset, Wasm GC lowering, scalar replacement, `offscript compare` |
| [`docs/web-platform.md`](docs/web-platform.md) | Web Platform APIs, `--web-linking`, `Intl`/`Temporal`/`WebAssembly`, WPT coverage, embedder hooks |
| [`docs/node-compat.md`](docs/node-compat.md) | Sandboxed Node.js layer (`--node-compat`), 46 built-ins, `Host` hooks, verified npm packages |
| [`docs/benchmarks.md`](docs/benchmarks.md) | JavaScript Zoo, Node.js (JIT and `--jitless`), QuickJS, and Hermes benchmarks |
| [`docs/security.md`](docs/security.md) | Host surface, capability lockdown, DoS/resource controls, cache/artifact trust boundaries |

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
offscript run examples/retained.ts                   # strict native TypeScript (default for .ts)
offscript run --mode js app.ts                       # any TypeScript (TS7 checked -> JS backend)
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
serve(request => new Response(`Hello from ${new URL(request.url).pathname}`));
```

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
| `.ts` | Strict native subset | Unboxed `f64`, GC structs/arrays, scalar replacement; single file ([guide](docs/native-typescript.md)) |
| `.ts --mode js` | TypeScript 7 (`tsrs`) | Generic Wasm GC backend; types become guarded hints (`--no-type-hints` disables). Multi-file imports. |
| `.js`, `.mjs` | Oxc | Generic Wasm GC backend for ES2025+ scripts and ES modules (cycles, top-level `await`, `import()`, JSON modules) |
| `eval` / `Function` | Oxc | Tier-0 interpreter with background native promotion for hot functions |
| `.wasm` | — | Precompiled Offscript artifact, executed directly |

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
use offscript::{JavascriptOptions, RunOptions};

fn main() -> anyhow::Result<()> {
    let js = offscript::compile_javascript_with_options(
        "console.log([1, 2, 3].map(x => x * 2).join());",
        JavascriptOptions::default(),
    )?;
    let opts = RunOptions { initial_heap_bytes: Some(16 << 20), ..Default::default() };
    assert_eq!(offscript::run_program(&js.wasm, opts)?, "2,4,6\n");

    let (src, hints) = offscript::checked_javascript_with_hints(
        "const greet = (name: string): string => `hi ${name}`; console.log(greet('wasm'));",
        false,
    )?;
    let ts = offscript::compile_javascript_with_hints(&src, JavascriptOptions::default(), &hints)?;
    print!("{}", offscript::run_program(&ts.wasm, RunOptions::default())?);
    Ok(())
}
```

Set `JavascriptOptions::node_compat = true` for Node.js (`offscript::NODE_COMPAT_DTS`
exports its `.d.ts`). Use `offscript::compile_native` / `run_native_program` for
strict native TypeScript ([API](docs/native-typescript.md#rust-embedding-api)).
Custom Wasmtime hosts implement `offscript::embedding::Host` and call
`offscript::embedding::link` ([Web hooks](docs/web-platform.md#embedder-hooks),
[Node hooks](docs/node-compat.md#embedding-host-integration)).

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

Same-window comparisons on identical inputs against QuickJS (`2026-06-04`),
Hermes (`v0.13.0`), Node.js 26 `--jitless`, and Node.js 26 (V8 JIT), plus the
49-workload suite ([`docs/benchmarks.md`](docs/benchmarks.md),
[`bench/RESULTS.md`](bench/RESULTS.md)):

- **JavaScript Zoo / Octane (13 benchmarks, geomean):** **2.07×** QuickJS,
  **1.73×** Hermes, and **1.20×** Node `--jitless` (`0.087×` full V8 JIT).
- **App & tooling JS (17 workloads, geomean time/iter):** `0.36×` QuickJS
  (2.8× faster), `0.49×` Hermes, and `0.86×` Node `--jitless` at **0.83×** Node's
  peak RSS (`3.02×` slower than V8 JIT overall; ahead of V8 JIT on `app-json`
  and `tooling-marked`). Across all 49 workloads: `1.01×` QuickJS-NG
  instructions; **81 ms** (`0.49G` instructions) cached YouTube watch-page visit.
- **Native TypeScript:** **20–100×** faster than QuickJS (10–25× faster than
  `--mode js`), with zero number boxes and zero GC allocations after scalar
  replacement.
- **Startup & standalone:** `compile --standalone` binaries start in **7.5 ms**
  at **24.7 MiB** peak RSS when cached (**26 ms / 25.4 MiB** cacheless `memfd`),
  vs. 19–22 ms / 42–45 MiB for Node.js and 2.2 ms / 3.1 MiB for QuickJS.

**Tradeoffs:** ~24 MiB empty-script RSS floor in release builds (vs. 3–4 MiB
QuickJS/Hermes) from Wasmtime + GC heap; first-run AOT compile cost (amortized
by `~/.cache/offscript`, precompiled runtimes, and `compile --standalone`);
optimizing JITs (V8 Maglev/TurboFan) still lead by 3–11× on polymorphic JS and
RegExp; `--lazy`, `--tiered`, and `--node-compat` remain experimental.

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
