# Offscript

**Offscript compiles TypeScript and JavaScript directly to WebAssembly GC and
executes it on [Wasmtime](https://wasmtime.dev/) 50 — with no V8, Node.js, or
other external JavaScript engine at compile time or at run time.**

It combines two compilers behind one CLI:

- **A strict native TypeScript compiler.** Type-checked TypeScript lowers to
  unboxed `f64` arithmetic, native Wasm GC structs and arrays, and
  scalar-replaced records, with no dynamic object model in the hot path.
- **A full ES2025+ JavaScript engine**, also used for type-checked TypeScript
  with `--mode js`. It has an [Oxc](https://oxc.rs/) frontend, the TypeScript 7
  checker ([`tsrs`](https://github.com/oxc-project/tsrs)), a Tier-0
  interpreter for `eval`/`Function` code with background native promotion,
  lazily compiled and cached multi-script pages, Web Platform APIs, and an
  opt-in, capability-sandboxed Node.js compatibility layer with 46 built-in
  modules (`--node-compat`).

> **Status:** pre-1.0. The core compilers and runtime are covered by Test262
> and a 49-workload benchmark suite. `--lazy`, `--tiered` and `--node-compat`
> are **experimental**.

## Platform support

| Platform | Status |
| --- | --- |
| Linux `x86_64` | Supported |
| Linux `aarch64` | Supported |
| macOS `aarch64` (Apple Silicon) | Supported |
| Windows | *Coming soon* |

## Quickstart

### Build

Single binary with embedded precompiled runtimes (about 0.1 s cold start):

```sh
./scripts/build-release.sh
```

Plain release build, including the HTTP server:

```sh
./scripts/cargo.sh build --locked --release --features http --bin offscript
# -> target/release/offscript
```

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

# A multi-script page: scripts run in order, sharing one global scope.
# External scripts are cached units; --inline scripts are compiled in turn.
offscript run vendor.js app.js --inline bootstrap.js
```

Useful `run` flags: `--gc-heap-mib N` (initial GC heap, default 16 MiB; it
grows), `--fuel N`, `--max-call-depth N` (default 1000; deeper calls throw a
catchable `RangeError`), `--microtask-budget N`, `--lazy`, `--tiered`.

### Compile ahead of time

```sh
offscript compile app.js -o app.wasm          # portable, self-contained Wasm
offscript compile --mode js app.ts -o app.wasm
offscript compile --link runtime app.js -o app.wasm  # small unit linked against this build's runtime
offscript run app.wasm
```

`compile` emits Wasm without executing the program. `--embed-source` keeps the
script text in a custom section for `Function.prototype.toString`.

### Serve HTTP

Requires a build with `--features http`. The program registers a fetch-style
handler:

```js
// hello.js
serve(request => new Response(`Hello from ${new URL(request.url).pathname}`));
```

```sh
offscript serve hello.js --listen 127.0.0.1:8000 --workers 4
offscript serve --mode js api.ts
```

`serve` also accepts `--timeout-ms`, `--max-requests`, `--gc-heap-mib` (default
2 MiB per worker), `--gc-idle-ms` and `--memory-details`. Use
`compile --runtime http` followed by `serve app.wasm` to separate compilation.

### REPL

```sh
offscript repl                     # persistent synchronous JavaScript
offscript repl --lang ts --mode js # checked TypeScript
```

Run `offscript --help` for every command and flag.

## Execution modes

| Input | Frontend | Backend and execution |
| --- | --- | --- |
| `.ts` | Strict native subset, type-checked | Native Wasm GC: unboxed `f64`, GC structs/arrays, scalar replacement. Single file. |
| `.ts --mode js` | TypeScript 7 (`tsrs`) checks and emits JavaScript | Generic Wasm GC backend; checker types become run-time-guarded hints (`--no-type-hints` disables them). Imports local `.ts`/`.js` files. |
| `.js`, `.mjs` | Oxc | Generic Wasm GC backend for ES2025+ scripts and ES modules (cycles, namespaces, re-exports, top-level `await`, `import()`, `import.meta`, JSON modules). |
| `eval` / `Function` | Oxc | Tier-0 interpreter first; hot functions are compiled natively in the background and promoted. |
| `.wasm` | — | A previously compiled Offscript artifact, run directly. |

JavaScript-mode programs link against a runtime compiled once per build and
cached in `~/.cache/offscript` (or `$OFFSCRIPT_CACHE_DIR` /
`$XDG_CACHE_HOME/offscript`), together with each script's compiled unit and
native code, so an unchanged program is not compiled again.

## Web Platform and Node.js compatibility

JavaScript-mode programs get the Web Platform globals (whole-program compiles
link only the groups a program names):

- `fetch`, `Request`, `Response`, `Headers`, `FormData`, `Blob`
- Web Streams, `CompressionStream` / `DecompressionStream`
- Web Crypto (`crypto.subtle`, `crypto.getRandomValues`)
- `URL`, `URLSearchParams`, `URLPattern`
- `TextEncoder` / `TextDecoder`, `atob` / `btoa`, `structuredClone`
- Timers, events, `AbortController`, `MessageChannel`, `performance`
- `Intl` (ICU4X), `Temporal`, `WebAssembly`

`--node-compat` adds an opt-in Node.js layer: `Buffer`, `process`,
`setImmediate`, and **46 `node:*` built-in modules** (also importable by bare
name), including `node:fs`, `node:http`, `node:net`, `node:tls`,
`node:crypto` (pure Rust), `node:zlib`, `node:stream`, `node:events`,
`node:async_hooks`, a virtual-FS `node:sqlite` that never touches the host
disk, and a preopen-jailed `node:wasi`. It runs packages such as Hono,
Express, Fastify, Drizzle, `pg`, `postgres` and `jose`.

The layer is **deny by default**: every capability (environment, working
directory, stdio, TCP/TLS, DNS, file system) is a defaulted hook on
`offscript::embedding::Host` that refuses unless the embedder grants it.
Without `--node-compat` none of it is linked. See
[`docs/node-compat.md`](docs/node-compat.md) for the module matrix, host hooks
and TypeScript declarations.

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
strict native TypeScript path. Hosts that own their Wasmtime `Store`
implement `offscript::embedding::Host` and call `offscript::embedding::link`
on their `Linker`; the hooks decide which capabilities (fetch, sockets, DNS,
files, `WebAssembly` compilation) a realm receives.

## Conformance and performance

### Test262

**96,875 of 102,994 Test262 variants pass (94.1%)** across all six scopes:
`core`, `annexB`, `proposals`, `intl402`, `staging` and `harness`.
`docs/test262-progress.svg` charts progress over time.

### Benchmarks

`bench/` holds a 49-workload suite (applications, tooling, Octane/Zoo and
micro workloads) measured against QuickJS-NG, V8 without its JIT and Hermes.
Methodology and full tables are in [`bench/README.md`](bench/README.md) and
[`bench/RESULTS.md`](bench/RESULTS.md).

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
  compilation. The local unit cache (`~/.cache/offscript`) and precompiled
  runtimes amortize it; later runs of unchanged code skip it.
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

Full attribution, including musl libc's math routines, `regress`, `reqwest`
and the javascript-zoo / Octane benchmarks, is in [`NOTICE`](NOTICE).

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
