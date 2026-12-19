# Offscript

**Run JavaScript and checked TypeScript with one user-space CLI.**
Offscript includes a Wasm GC runtime, a bytecode interpreter and a native
compiler. You can run your source directly without installing Node.js, V8,
Wasmtime, a VM or a kernel module.

Built with [Oxc](https://oxc.rs/) and [TypeScript 7](https://github.com/oxc-project/tsrs),
Offscript supports scripts, ES module graphs and `node_modules` packages. It ships built-in
[Web Platform APIs](docs/web-platform.md), a
[Node.js compatibility layer](docs/node-compat.md) (`--node`, 46 built-in
modules), HTTP serving (`offscript serve`), and single-file native executables
(`offscript compile`).

**Standard ECMAScript conformance: 99.89% of Test262** (`core` + `annexB`,
91,595 / 91,698 variants; [details](#test262)).

> **Status:** pre-1.0 (v0.1). `--node` and the
> [native TypeScript subset](#experimental-native-typescript-subset)
> (`--mode native`) are **experimental**.

## How it works

`offscript run` starts eligible JavaScript in the Tier 0 bytecode interpreter.
It counts calls and compiles hot functions in the background through Wasm GC
and Cranelift. The same process can start using native code on later calls.
Dynamic code from `eval` and `Function` also supports tiering.

Some constructs need native code immediately. Module graphs need a loader,
and TypeScript goes through type checking and compilation first. The shared
runtime and cached code live in the executable or in the private cache
(`$OFFSCRIPT_CACHE_DIR`, `$XDG_CACHE_HOME/offscript` or `~/.cache/offscript`).

**Note on Wasm runtimes:** Offscript emits standard W3C Wasm GC bytecode with
small host imports (`offscript:*`) for weak references and optional host I/O.
In browsers and Node.js (V8), a JS host shim backs `WeakRef` / `WeakMap` /
`FinalizationRegistry` natively, so compiled `.wasm` modules run on V8's Wasm
engine. For standalone native execution without V8, stock upstream `wasmtime`
does not yet expose ephemerons or `WeakRef` on Wasm GC references, so Offscript
ships against its own [Wasmtime fork](https://github.com/jeromegn/wasmtime) (compiled
`.wasm` outputs will not run directly under stock `wasmtime run`).

## Documentation

| Guide | Covers |
| --- | --- |
| [`docs/web-platform.md`](docs/web-platform.md) | Web Platform APIs, `Intl`/`Temporal`/`WebAssembly`, WPT coverage, embedder hooks |
| [`docs/node-compat.md`](docs/node-compat.md) | Node.js layer (`--node`), 46 built-ins, `node_modules` resolution, CLI and `Host` I/O, verified npm packages |
| [`docs/http-runtime.md`](docs/http-runtime.md) | Per-worker HTTP runtime, direct framing, and guest Web fast paths |
| [`docs/benchmarks.md`](docs/benchmarks.md) | HTTP, multi-tenant density, JavaScript Zoo, Node.js, Deno, Bun, QuickJS, and Hermes benchmarks |
| [`docs/security.md`](docs/security.md) | CLI vs library trust model, capability lockdown, DoS/resource controls, cache/artifact trust boundaries |
| [`docs/native-typescript.md`](docs/native-typescript.md) | Experimental native TypeScript subset (`--mode native`), Wasm GC lowering, scalar replacement |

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

### Install

The CLI is a single executable. Release builds include the user-space HTTP
server and precompiled runtimes for scripts, `--node`, and HTTP workers.
You can extract a build archive and put `offscript` on your PATH, or use the
installer from this checkout. Keep the matching `.sha256` beside the archive.

```sh
sh scripts/install.sh --from ./offscript-VERSION-TARGET.tar.gz
export PATH="$HOME/.local/bin:$PATH"
offscript --version
offscript help run
```

The installer verifies the archive and runs the binary before replacing
`~/.local/bin/offscript`. Set `OFFSCRIPT_INSTALL_DIR` to choose another directory.
Once a GitHub release is available, `sh scripts/install.sh` downloads the latest
version for your platform. Set `OFFSCRIPT_VERSION` to pin a release tag.

### Build from source

Use the pinned Rust 1.99.0 toolchain (`rust-toolchain.toml`). Cargo fetches the
exact Wasmtime fork revision, so a single Offscript checkout is sufficient.

```sh
./scripts/build-release.sh                              # release build with embedded precompiled runtimes
cargo build --locked --release --bin offscript          # plain release build (runtimes compile on first use)
```

| Cargo feature | Default | Purpose |
| --- | :---: | --- |
| `http` | yes | `offscript serve`, `compile --runtime http`, and the CLI's outbound `fetch` |
| `jemalloc` | yes | jemalloc native allocator (`--no-default-features` uses the system allocator) |
| `web-crypto` | yes | Pure-Rust Web Crypto (`crypto.subtle`) host services |
| `web-compression` | yes | Pure-Rust `CompressionStream` / `DecompressionStream` (gzip, deflate, deflate-raw, brotli) |
| `node-sqlite` | yes | `node:sqlite` over an in-process VFS |
| `intl-all-locales` | no | Full locale `Intl` data instead of the default set |
| `intl-segmenter-dictionaries` | no | `Intl.Segmenter` word dictionaries and LSTM models (~4 MB) |

### Run

```sh
offscript run app.js                       # start a JavaScript script
offscript run app.mjs                      # load an ES module graph
offscript run app.ts                       # TypeScript: checked by TypeScript 7, then compiled
offscript run --node cli.ts -- --port 8080 # Node.js APIs and node_modules; args after -- go to process.argv
```

Classic JavaScript and explicit ES modules (`.mjs` or `--module`) use tiered
execution by default. A `.js` entry with static imports or exports keeps the
checked graph loader. Checked TypeScript and `--node` also keep their existing
compilation paths. Pass `--link runtime` for eager compilation with the shared
runtime or `--link whole` to optimize across the program before execution.
Whole-program compilation is a separate choice. A running script does not
automatically switch to that layout.

`.ts` and `.mts` files are type-checked with TypeScript 7 and compiled through
the full JavaScript backend; their types become runtime-guarded optimization
hints. Useful `run` flags: `--gc-heap-mib N` (initial GC heap, default 16 MiB;
grows), `--fuel N`, `--max-call-depth N` (default 1000; throws a catchable
`RangeError`), and `--microtask-budget N`.

### Compile a native executable

```sh
offscript compile app.ts -o ./app                       # single native executable
offscript compile --node cli.ts -o ./my-cli             # forwards CLI args to process.argv
offscript compile --runtime http server.ts -o ./my-server   # accepts --listen and --workers
offscript compile app.ts --target linux-aarch64 -o ./app-arm64
```

`offscript compile` produces one self-contained executable that embeds
Wasmtime, the program's precompiled native code, and a compressed fallback. A
cached start takes **7.5 ms** at **24.7 MiB** peak RSS. `--target` selects the
CPU level (`baseline`, `x86-64-v2`, `x86-64-v3`, `native`) or another platform
(`linux-x86_64`, `linux-aarch64`, `macos-aarch64`). A cross-platform build needs
that platform's runner binary: `offscript compile` asks `[y/N]` before
downloading the matching runner from GitHub Releases, or takes `--runner PATH`,
`--yes`, or `$OFFSCRIPT_RUNNER_DIR`.

To get the raw module instead of an executable, pass `--wasm`:

```sh
offscript compile --wasm app.ts -o app.wasm && offscript run app.wasm
```

The result is a Wasm GC module for `offscript run`, the Rust embedding API, or
a browser/V8 host shim (not a WASI or stock-`wasmtime run` binary; see
[How it works](#how-it-works)).

### Serve HTTP

```js
// hello.ts
export default {
  fetch(request: Request) {
    return new Response(`Hello from ${new URL(request.url).pathname}`);
  },
};
```

```sh
offscript serve hello.ts --listen 127.0.0.1:8000 --workers 4
```

`serve` runs in user space. Eligible source starts in the Tier 0 interpreter
against the shared HTTP runtime. Workers group hot functions by module,
compile them in the background and install them without restarting the app.
They can reuse matching code across workers and restarts. Each worker
keeps its own JavaScript state.
Type checking, module loading and native-only code still take startup time.
No training run, kernel module or separate build command is required.

Use `--link whole` to compile the full program before listening for maximum
cross-module optimization. Use `--link runtime` to require tiered startup.
By default, unsupported inputs can fall back to whole-program compilation
before any application code runs. See [HTTP startup](docs/http-runtime.md#startup-and-promotion)
for details.

`serve` (and `compile --runtime http`) accepts `.js`, `.mjs`, `.ts`, and `.mts`
(or a module compiled with `compile --wasm --runtime http`) and resolves npm
packages such as `hono` and `zod` directly from `node_modules/` with no
external bundler. Service Worker
`addEventListener("fetch", event => event.respondWith(...))` and legacy
`serve(handler)` are also supported. Other flags: `--timeout-ms`,
`--max-requests`, `--gc-heap-mib` (default 16 MiB per worker),
`--gc-target-percent`, `--gc-idle-ms`, and `--memory-details`.

### REPL

```sh
offscript repl              # persistent JavaScript REPL
offscript repl --lang ts    # TypeScript
```

Run `offscript --help` for all commands and flags.

## Execution modes

| Input | Frontend | Backend & execution |
| --- | --- | --- |
| `.js`, `.mjs` | Oxc | Wasm GC backend for ES2025+ scripts and ES modules (cycles, top-level `await`, `import()`, JSON modules) |
| `.ts`, `.mts` | TypeScript 7 (`tsrs`) | Same backend; types become guarded hints (`--no-type-hints` disables). Multi-file imports. |
| `eval` / `Function` | Oxc | Tier-0 interpreter with background native promotion for hot functions |
| `.wasm` | — | Offscript Wasm GC module (from `compile --wasm`), executed directly |
| `.ts --mode native` | Experimental native subset | Unboxed `f64`, GC structs/arrays, scalar replacement; single file ([details](#experimental-native-typescript-subset)) |

Programs link against a per-build runtime and unit cache in `~/.cache/offscript`
(or `$OFFSCRIPT_CACHE_DIR` / `$XDG_CACHE_HOME/offscript`), so unchanged scripts
skip recompilation.

## Web Platform & Node.js compatibility

- **Web Platform** ([`docs/web-platform.md`](docs/web-platform.md)): built into
  the Wasm GC runtime (no JS polyfills), with lazy globals and dead-group
  stripping — `fetch`/`Request`/`Response`/`Headers`/`FormData`/`Blob`/`File`,
  WHATWG Streams + `CompressionStream`/`DecompressionStream`, pure-Rust Web
  Crypto, `URL`/`URLPattern`, `TextEncoder`/`TextDecoder`, `structuredClone`,
  timers/events/`AbortController`/`MessageChannel`/`performance`, `Intl`
  (ICU4X), `Temporal`, and `WebAssembly`.
- **Node.js** (`--node`, [`docs/node-compat.md`](docs/node-compat.md)): opt-in
  and zero-overhead when off. Adds 6 globals (`Buffer`, `process`,
  `setImmediate`, `clearImmediate`, `global`, `WebSocket`) and 46 `node:*`/bare
  built-ins (`node:http`, pure-Rust `node:crypto`/`node:zlib`, `node:fs`,
  `node:net`/`node:tls` with STARTTLS, `node:sqlite`, preopen-jailed
  `node:wasi`, `createRequire`). 169 unmodified npm packages are verified
  (React 19 / Vue 3 SSR, Hono, Express, Fastify, Drizzle, `pg`, `ioredis`,
  Stripe, OpenAI, Anthropic, `jose`, `@resvg/resvg-wasm`). `--node-compat` is
  accepted as an alias.

**CLI vs library.** On the CLI (`offscript run` and executables from
`offscript compile`), Offscript resolves `node_modules/`
packages natively in Rust (`package.json` `exports`/`imports`/`main`, ES modules
and static CommonJS), and `--node` programs get the real host filesystem
(`node:fs`), DNS (`node:dns`), environment, working directory, argv, and
outbound `fetch` — the CLI trusts the program the way `node` does, with no
`--allow-*` flags. The Rust library (`offscript::embedding::Host`) is the
opposite: **every I/O hook is denied by default** and an embedder opts in hook
by hook. See [`docs/security.md`](docs/security.md).

## Embedding in Rust

```toml
[dependencies]
offscript = { git = "https://github.com/jeromegn/offscript" }
```

A plain git dependency is enough: no `[patch.crates-io]` block is needed, and
Offscript re-exports its Wasmtime as `offscript::wasmtime`, so embedders use the
same extended engine without depending on the fork themselves.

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
`compile_javascript_with_options` for the Node.js layer
(`offscript::NODE_COMPAT_DTS` exports its `.d.ts`), or type-check TypeScript
first with `checked_javascript_with_hints` and `compile_javascript_with_hints`.
Custom hosts implement `offscript::embedding::Host` and call
`offscript::embedding::link`. All I/O is denied until a hook grants it; to grant
real I/O, delegate to or wrap the CLI's own implementations,
`offscript::embedding::{StdFs, StdDns, HttpFetch, StdEnv}` — for example
`StdFs::rooted(jail_dir)` for a filesystem confined to one directory
([Web hooks](docs/web-platform.md#embedder-hooks),
[Node hooks](docs/node-compat.md#embedding-host-integration)).

## Experimental: Native TypeScript subset

> **Experimental.** `.ts` files compile as full TypeScript by default;
> `--mode native` opts into this subset.

`offscript run --mode native kernel.ts` compiles a small, strictly proven
single-file numeric and record subset of TypeScript directly to unboxed `f64`,
native Wasm GC `struct`/`array` types, and scalar-replaced locals with no
dynamic object overhead. Unsupported constructs are compile-time errors rather
than silent fallbacks ([`docs/native-typescript.md`](docs/native-typescript.md)).

The longer-term direction is hybrid compilation: statically proven hot paths
compiled natively while the rest of a TypeScript program runs on the general
engine. Today the default TypeScript mode already feeds TypeScript 7 types into
the JavaScript backend as runtime-guarded hints.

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

Same-window full-engine comparisons on identical inputs against Node.js 26 (V8
JIT and `--jitless`), Deno 2.9, Bun 1.3, QuickJS (`2026-06-04`), and Hermes
(`v0.13.0`); methods and full tables are in [`docs/benchmarks.md`](docs/benchmarks.md).

- **Multi-tenant sandbox density (100 live, warm, isolated tenants in 1 host process):**
  Sharing one `Engine` and precompiled runtime `.cwasm` across 100 `wasmtime::Store`s
  adds **`+1.65 MiB / tenant`** (**`201.5 MiB`** total RSS) on webhook/rule
  sandboxes vs. Bun JSC Workers **`385.2 MiB`** (`+3.33 MiB/tenant`), Deno V8
  Workers **`780.5 MiB`** (`+7.44`), and Node `worker_threads` **`857.4 MiB`**
  (`+8.08`); and **`+2.76 MiB / tenant`** (**`314.4 MiB`** total) on full
  Hono 4.13 + Zod 3.25 + Preact 10 apps vs. Bun **`698.1 MiB`** (`+6.32`), Deno
  **`1,230.5 MiB`** (`+11.91`), and Node **`1,674.9 MiB`** (`+16.18`) —
  **2.0–5.9× denser** per tenant with Wasm memory caps and CPU fuel budgets.
- **HTTP server & real applications (4 workers, `c=128`, real TCP):**
  - *Bare HTTP/1.1:* **`356k req/s`** (`0.69 ms` p99, **`42.7 MiB`** peak RSS)
    on `GET /fixed` and **`218k req/s`** (**`0.91 ms` p99 — lowest of all 4**,
    **`43.5 MiB`** peak RSS) on 1 KB `POST /json`, edging past Deno (`215k`,
    `2.21 ms` p99, `351.5 MiB`) in **1/8th** the memory and **9.4×** less memory
    than Node `cluster` (`299k`, `410.3 MiB`; Bun `339k`, `91.4 MiB`).
  - *Unbundled Hono 4.13 + Zod 3.25 + Preact 10:* **`240.2k req/s`** on Hono
    `GET /fixed` (**+26%** ahead of Node.js 26 `190.3k`, **`53.7 MiB`** peak RSS)
    and **`137.7k req/s`** on Zod-validated `POST /json` (**+54%** ahead of
    Node.js 26 `89.5k`, with the lowest p99 at **`1.76 ms`** vs. `2.29–4.65 ms`,
    behind Deno `236.4k` and Bun `200.7k`) at **`54.1 MiB`** peak RSS vs.
    **`394–578 MiB`** (**7.3–10.7× less RAM**). On 12-card Preact
    `renderToString` SSR (`3.5 KB` HTML), Offscript serves **`20.9k req/s`** at
    **`54.7 MiB`** peak RSS vs. **`357–603 MiB`** (`66.1k–99.4k req/s` on JIT
    engines — highest throughput per MiB of RAM across all 4 runtimes).
- **JavaScript Zoo / Octane (13 benchmarks, geomean):** **2.07×** QuickJS,
  **1.73×** Hermes, and **1.20×** Node `--jitless` (`0.087×` full V8 JIT).
- **App & tooling JS (17 workloads, geomean time/iter):** `0.36×` QuickJS
  (2.8× faster), `0.49×` Hermes, and `0.86×` Node `--jitless` at **0.83×** Node's
  peak RSS (`3.02×` slower than V8 JIT overall; ahead of V8 JIT on `app-json`
  and `tooling-marked`).
- **Startup & executables:** `offscript compile` executables start in
  **7.5 ms** at **24.7 MiB** peak RSS when cached (**26 ms / 25.4 MiB**
  cacheless `memfd`), vs. 19–22 ms / 42–45 MiB for Node.js and 2.2 ms / 3.1 MiB
  for QuickJS.

**Tradeoffs:** ~24 MiB empty-script RSS floor in release builds (vs. 3–4 MiB
QuickJS/Hermes) from Wasmtime + GC heap; first-run AOT compile cost (amortized
by `~/.cache/offscript`, embedded precompiled runtimes, and `offscript
compile`); optimizing JITs (V8 Maglev/TurboFan) still lead by 3–11× on
polymorphic JS and RegExp; `--node` and native TypeScript mode remain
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
