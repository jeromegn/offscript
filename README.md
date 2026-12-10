# Offscript

**Offscript compiles TypeScript and JavaScript directly to WebAssembly GC and
executes it on [Wasmtime](https://wasmtime.dev/) 50 — with no V8, Node.js, or
other external JavaScript engine at compile time or at run time.**

It combines two compilers behind one CLI:

- **A strict native TypeScript compiler.** Type-checked TypeScript lowers to
  unboxed `f64` arithmetic, native Wasm GC structs and arrays, and
  scalar-replaced records, with no dynamic object model in the hot path.
  See [`docs/native-typescript.md`](docs/native-typescript.md).
- **A full ES2025+ JavaScript engine**, also used for type-checked TypeScript
  with `--mode js`. It has an [Oxc](https://oxc.rs/) frontend, the TypeScript 7
  checker ([`tsrs`](https://github.com/oxc-project/tsrs)), a Tier-0
  interpreter for `eval`/`Function` code with background native promotion,
  lazily compiled and cached multi-script pages, built-in
  [Web Platform APIs](docs/web-platform.md), and an opt-in,
  capability-sandboxed [Node.js compatibility layer](docs/node-compat.md)
  with 46 built-in modules (`--node-compat`).

**Standard ECMAScript conformance: 99.89% of Test262** (`core` + `annexB`,
91,595 of 91,698 variants). [Details below](#test262).

> **Status:** pre-1.0. The core compilers and runtime are covered by Test262
> and a 49-workload benchmark suite. `--lazy`, `--tiered` and `--node-compat`
> are **experimental**.

## Documentation

| Guide | Covers |
| --- | --- |
| [`docs/native-typescript.md`](docs/native-typescript.md) | Strict native TypeScript subset, Wasm GC lowering, scalar replacement, and `offscript compare` |
| [`docs/web-platform.md`](docs/web-platform.md) | Web Platform APIs, WPT coverage, `--web-linking`, `Intl`/`Temporal`/`WebAssembly`, and embedder hooks |
| [`docs/node-compat.md`](docs/node-compat.md) | Sandboxed Node.js compatibility layer (`--node-compat`), 46 built-ins, `Host` hooks, and verified ecosystem packages |
| [`docs/benchmarks.md`](docs/benchmarks.md) | JavaScript Zoo, Node.js (JIT and `--jitless`), QuickJS, and Hermes performance & memory benchmarks |
| [`docs/security.md`](docs/security.md) | Host surface area, capability lockdown, DoS and resource controls, cache and precompiled-artifact trust boundaries, and best practices |

## Platform support

| Platform | Status |
| --- | --- |
| Linux `x86_64` | Supported |
| Linux `aarch64` | Supported |
| macOS `aarch64` (Apple Silicon) | Supported |
| Windows | *Coming soon* |

`WebAssembly` JSPI (`WebAssembly.Suspending` / `WebAssembly.promising`) is
currently enabled on `x86_64` Unix hosts. On `aarch64`, the standard
`WebAssembly` JS API is available without JSPI's stack switching.

## Quickstart

### Install

Pre-built binaries for Linux `x86_64`, Linux `aarch64` and macOS `aarch64`
are attached to each GitHub Release (the repository's Releases page) as
`offscript-VERSION-TARGET.tar.gz` with a `.sha256` checksum. Each is a single
executable with embedded precompiled runtimes (about 0.1 s cold start) and the
HTTP server.

### Build from source

The same two-stage single-file build the release workflow uses (features
default to `http`; override with `OFFSCRIPT_RELEASE_FEATURES`):

```sh
./scripts/build-release.sh
# -> target/release/offscript
```

Plain release build, including the HTTP server:

```sh
./scripts/cargo.sh build --locked --release --features http --bin offscript
```

`scripts/cargo.sh` uses the pinned Rust 1.99.0 toolchain from
`rust-toolchain.toml`.

#### Cargo features

| Feature | Default | Purpose |
| --- | :---: | --- |
| `jemalloc` | yes | jemalloc as the native allocator (`--no-default-features` selects the system allocator) |
| `web-crypto` | yes | Pure-Rust Web Crypto (`crypto.subtle`) host services |
| `web-compression` | yes | Pure-Rust `CompressionStream` / `DecompressionStream` (gzip, deflate, deflate-raw, brotli) |
| `node-sqlite` | yes | Sandboxed `node:sqlite` over a virtual VFS that never touches the host disk |
| `http` | no | `offscript serve` and `compile --runtime http` |
| `intl-all-locales` | no | Carry every locale's `Intl` data instead of the default set |
| `intl-segmenter-dictionaries` | no | `Intl.Segmenter` word dictionaries and LSTM models (about 4 MB) |

### Run

```sh
# JavaScript (classic script, or an ES module graph for .mjs / --module)
offscript run app.js
offscript run main.mjs

# Strict native TypeScript (the default for .ts)
offscript run examples/navier-stokes.ts

# Any TypeScript: checked by TypeScript 7, compiled by the JavaScript backend
offscript run --mode js app.ts

# Node.js applications and packages (experimental)
offscript run --node-compat server.mjs
offscript run --mode js --node-compat server.ts

# Pass arguments to the script (process.argv) after --
offscript run --node-compat cli.mjs -- --port 8080

# A multi-script page: scripts run in order, sharing one global scope.
# External scripts are cached units; --inline scripts are compiled in turn.
offscript run vendor.js app.js --inline bootstrap.js
```

Useful `run` flags: `--gc-heap-mib N` (initial GC heap, default 16 MiB; it
grows), `--fuel N`, `--max-call-depth N` (default 1000; deeper calls throw a
catchable `RangeError`), `--microtask-budget N`, `--link whole|runtime`,
`--no-type-hints`, `--lazy`, `--tiered`.

### Compile ahead of time & standalone binaries

```sh
# Standalone native executable (embeds Wasmtime + precompiled native code + Wasm fallback)
offscript compile --standalone app.js -o ./app
offscript compile --standalone --mode js --node-compat cli.ts -o ./my-cli
offscript compile --standalone --runtime http server.js -o ./my-server

# Cross-compile standalone binary for another target (Linux x86_64/aarch64, macOS aarch64)
offscript compile --standalone app.js --target linux-aarch64 --runner ./offscript-aarch64 -o ./app-arm64

# Portable Offscript Wasm artifact (.wasm)
offscript compile app.js -o app.wasm
offscript run app.wasm
```

`--standalone` produces a self-contained single-file executable that contains
the Wasmtime runtime, precompiled native machine code (`.cwasm`) for the target
and a compressed `.wasm` fallback. `--target` selects an x86-64 CPU level
(`baseline`, `x86-64-v2`, `x86-64-v3` or `native`) or another platform
(`linux-x86_64`, `linux-aarch64`, `macos-aarch64`); cross-platform targets take
an Offscript executable for that platform through `--runner`. A standalone
program forwards its command-line arguments to `process.argv`; one compiled
with `--runtime http` accepts `--listen` and `--workers` instead.

Without `--standalone`, `compile` emits Wasm without executing the program.
`--link runtime` emits a small unit linked against this build's runtime
instead of a self-contained module, `--web-linking names|conservative|all`
selects which Web API groups a whole program carries (see
[`docs/web-platform.md`](docs/web-platform.md#zero-unused-cost-linking---web-linking)),
and `--embed-source` keeps the script text in a custom section for
`Function.prototype.toString`.

### Serve HTTP

Requires a build with `--features http` (release binaries include it). The
program registers a fetch-style handler:

```js
// hello.js
serve(request => new Response(`Hello from ${new URL(request.url).pathname}`));
```

```sh
offscript serve hello.js --listen 127.0.0.1:8000 --workers 4
offscript serve --mode js api.ts
```

`serve` also accepts `--timeout-ms`, `--max-requests`, `--gc-heap-mib` (default
2 MiB per worker), `--gc-target-percent`, `--gc-idle-ms` and
`--memory-details`. Use `compile --runtime http` followed by `serve app.wasm`
to separate compilation.

### REPL

```sh
offscript repl                     # persistent synchronous JavaScript
offscript repl --lang ts --mode js # checked TypeScript
```

Run `offscript --help` for every command and flag.

## Execution modes

| Input | Frontend | Backend and execution |
| --- | --- | --- |
| `.ts` | Strict native subset, type-checked | Native Wasm GC: unboxed `f64`, GC structs/arrays, scalar replacement. Single file. ([guide](docs/native-typescript.md)) |
| `.ts --mode js` | TypeScript 7 (`tsrs`) checks and emits JavaScript | Generic Wasm GC backend; checker types become run-time-guarded hints (`--no-type-hints` disables them). Imports local `.ts`/`.js` files. |
| `.js`, `.mjs` | Oxc | Generic Wasm GC backend for ES2025+ scripts and ES modules (cycles, namespaces, re-exports, top-level `await`, `import()`, `import.meta`, JSON modules). |
| `eval` / `Function` | Oxc | Tier-0 interpreter first; hot functions are compiled natively in the background and promoted. |
| `.wasm` | — | A previously compiled Offscript artifact, run directly. |

JavaScript-mode programs link against a runtime compiled once per build and
cached in `~/.cache/offscript` (or `$OFFSCRIPT_CACHE_DIR` /
`$XDG_CACHE_HOME/offscript`), together with each script's compiled unit and
native code, so an unchanged program is not compiled again.

## Web Platform and Node.js compatibility

JavaScript-mode programs get the Web Platform globals, implemented inside the
Wasm GC runtime with no JavaScript polyfill files at run time. Whole-program
compiles link only the groups a program names. See
[`docs/web-platform.md`](docs/web-platform.md) for the full matrix, options and
WPT results.

- `fetch`, `Request`, `Response`, `Headers`, `FormData`, `Blob`, `File`
- WHATWG Streams, `CompressionStream` / `DecompressionStream`
- Web Crypto (`crypto.subtle`, `crypto.getRandomValues`, `crypto.randomUUID`)
- `URL`, `URLSearchParams`, `URLPattern`
- `TextEncoder` / `TextDecoder`, `atob` / `btoa`, `structuredClone`
- Timers, events, `AbortController`, `MessageChannel`, `performance`
- `Intl` (ICU4X), `Temporal`, `WebAssembly`

`--node-compat` adds an opt-in Node.js layer:

- **6 globals:** `Buffer`, `process`, `setImmediate`, `clearImmediate`,
  `global` and `WebSocket`.
- **46 `node:*` built-in modules**, also importable by bare name, plus
  `createRequire` from `node:module`. They include `node:http`, `node:crypto`
  (pure Rust), `node:zlib`, `node:stream`, `node:events`, `node:async_hooks`
  and virtual, host-backed `node:fs`, `node:net`, `node:tls` (including
  STARTTLS upgrades), a `node:sqlite` that never touches the host disk, and a
  preopen-jailed `node:wasi`.
- **169 unmodified npm packages verified**, including React 19 SSR, Vue 3 SSR,
  Hono, Express, Koa, Fastify, Drizzle, Kysely, `pg`, `postgres`, `mysql2`,
  `ioredis`, Stripe, OpenAI, Anthropic, `jose` and `@resvg/resvg-wasm`.

The layer is **deny by default**: every capability (environment, working
directory, arguments, stdio, TCP/TLS, DNS, file system) is a defaulted hook on
`offscript::embedding::Host` that refuses unless the embedder grants it.
Without `--node-compat` none of it is linked. See
[`docs/node-compat.md`](docs/node-compat.md) for the module matrix, host hooks
and TypeScript declarations. [`docs/security.md`](docs/security.md) covers
the sandbox model and resource limits.

## Embedding in Rust

The `offscript` crate exposes the compilers and a ready-made runner:

```rust
use offscript::{JavascriptOptions, RunOptions};

fn main() -> anyhow::Result<()> {
    // JavaScript -> Wasm GC, executed on Wasmtime.
    let js = offscript::compile_javascript_with_options(
        "console.log([1, 2, 3].map(x => x * 2).join());",
        JavascriptOptions::default(),
    )?;
    let options = RunOptions { initial_heap_bytes: Some(16 << 20), ..Default::default() };
    assert_eq!(offscript::run_program(&js.wasm, options)?, "2,4,6\n");

    // Checked TypeScript (`--mode js`): TS7 types become guarded hints.
    let (source, hints) = offscript::checked_javascript_with_hints(
        "const greet = (name: string): string => `hi ${name}`; console.log(greet('wasm'));",
        false,
    )?;
    let ts = offscript::compile_javascript_with_hints(&source, JavascriptOptions::default(), &hints)?;
    print!("{}", offscript::run_program(&ts.wasm, RunOptions::default())?);
    Ok(())
}
```

Set `JavascriptOptions::node_compat = true` for the Node.js layer;
`offscript::NODE_COMPAT_DTS` holds its TypeScript declarations.
`offscript::compile_native` and `offscript::run_native_program` cover the
strict native TypeScript path ([guide](docs/native-typescript.md#rust-embedding-api)).
Hosts that own their Wasmtime `Store` implement `offscript::embedding::Host`
and call `offscript::embedding::link` on their `Linker`; the hooks decide which
capabilities (fetch, sockets, DNS, files, `WebAssembly` compilation) a realm
receives ([Web Platform hooks](docs/web-platform.md#javascriptoptions-and-embedder-hooks),
[Node.js hooks](docs/node-compat.md#embedding-host-integration-embeddinghost)).

## Conformance and performance

### Test262

| Selection | Files | Passing variants | Pass rate |
| --- | ---: | ---: | ---: |
| **Standard ECMAScript** (`core` + `annexB`) | 47,792 | **91,595 / 91,698** | **99.89%** |
| All six scopes (adds `intl402`, `staging`, `harness`, `proposals`) | 53,616 | 96,875 / 102,994 | 94.1% |

The standard suite has only 103 non-passing variants. The all-scopes figure
also counts `intl402` (ECMA-402 `Intl`), `staging` (tests not yet merged
into the main suite), the `harness` self-tests, and `proposals`, which
includes unshipped Stage 1–3 TC39 proposals. The two figures come from full
runs recorded on 2026-11-05 and 2026-11-08 under
[`tests/test262-progress/`](tests/test262-progress/).
[`docs/test262-progress.svg`](docs/test262-progress.svg) charts earlier
feature-group checkpoints, not these full-suite runs.

### Benchmarks

`bench/` holds a 49-workload suite (applications, tooling, Octane/Zoo and
micro workloads) measured against QuickJS-NG, V8 without its JIT and Hermes.
Methodology and full tables are in [`bench/README.md`](bench/README.md),
[`bench/RESULTS.md`](bench/RESULTS.md) and
[`docs/benchmarks.md`](docs/benchmarks.md).

- **Instructions:** `1.01×` QuickJS-NG's instruction count (geometric mean),
  with fewer instructions on 22 of 49 workloads.
- **Cycles:** `0.84×` QuickJS-NG's cycles on the 12 workloads re-measured on
  all engines in one quiet window.
- **Real pages:** a cached visit of the YouTube watch page's scripts runs in
  **81 ms** (`0.49G` instructions).

Tradeoffs, stated plainly:

- **Memory floor.** An empty script peaks at about 24 MiB RSS, against
  3.4 MiB for QuickJS-NG; Wasmtime, the Wasm GC heap and the runtime module
  set that floor.
- **Cold compilation.** The first run of a program pays for Wasmtime's native
  compilation. The local unit cache (`~/.cache/offscript`), precompiled
  runtimes and `compile --standalone` amortize it; later runs of unchanged
  code skip it.
- **Experimental features.** `--lazy` (compile functions on first call),
  `--tiered` (interpret, then compile hot functions) and `--node-compat` are
  usable but not yet stable.

## Acknowledgments

Offscript would not exist without **Piotr Sarnacki
([@drogus](https://github.com/drogus))**. His
[JAWSM](https://github.com/drogus/jawsm) — a JavaScript compiler targeting
WebAssembly GC — inspired Offscript in the first place, and its runtime,
together with his [Tarnik](https://github.com/drogus/tarnik) Wasm AST, gave
Offscript the original JS-on-Wasm-GC runtime and Wasm IR foundations. Both
live on, heavily evolved, as `crates/wasm-runtime` and `crates/wasm-ir`.
Thank you, Piotr.

Offscript also builds on:

- [Oxc](https://github.com/oxc-project/oxc) and
  [`tsrs`](https://github.com/oxc-project/tsrs) — the JavaScript/TypeScript
  parser and the TypeScript 7 checker.
- [Wasmtime and Cranelift](https://github.com/bytecodealliance/wasmtime) —
  the WebAssembly runtime and code generator everything runs on.
- [ICU4X](https://github.com/unicode-org/icu4x) — `Intl` and Unicode data.
- [`temporal_rs`](https://github.com/boa-dev/temporal) — `Temporal`.

Full attribution, including musl libc's math routines, `regress`,
`unicode-id-start`, `wast` and the javascript-zoo / Octane benchmarks, is in
[`NOTICE`](NOTICE).

## License

Offscript is dual-licensed under either of

- MIT License ([`LICENSE-MIT`](LICENSE-MIT))
- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))

at your option (`MIT OR Apache-2.0`). Components derived from Apache-2.0
works, such as the JAWSM- and Tarnik-derived crates, are governed by the
Apache License 2.0. See [`NOTICE`](NOTICE) for third-party attributions.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in Offscript, as defined in the Apache-2.0 license,
shall be dual-licensed as above, without any additional terms or conditions.
