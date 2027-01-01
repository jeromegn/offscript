# Offscript

**Run JavaScript and checked TypeScript, serve HTTP, and compile to WebAssembly
or a native executable with one CLI.** Offscript runs in user space. The
executable includes the interpreter, compiler and Wasm GC runtime. You don't
need a separate Node.js or Wasmtime installation, a VM or a kernel module.

The [Node.js compatibility layer](docs/node-compat.md)
and [native TypeScript subset](#experimental-native-typescript-subset) are
experimental.

[Join us on Discord](https://discord.gg/GY7BvADQ58) to ask questions and share
what you're building with Offscript.

## Quickstart

Try the [TypeScript playground](https://offscript.run/playground/) in your
browser or [install the CLI](https://offscript.run/docs/install/).
The [runnable examples](examples/README.md) cover scripts, HTTP servers,
Rust sandboxes and a desktop app.

### Install

Install the CLI on Linux or macOS with Apple silicon.

```sh
curl -fsSL https://offscript.run/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
offscript --version
```

For an offline install, put `install.sh`, the archive for your platform
and its matching `.sha256` file in the same directory. From there, run
`sh ./install.sh --from ./offscript-*.tar.gz`. A source checkout includes
[the installer](site/install.sh) and [build instructions](#build-from-source).

The installer checks the archive's SHA-256 and tests the new binary before
replacing `~/.local/bin/offscript`. Set `OFFSCRIPT_INSTALL_DIR` to choose a
different directory. If needed, add the `export PATH` line to your shell's
startup file. See [platform support](#platform-support) and
[updating the CLI](#updating-the-cli).

### Run a script

```sh
offscript -e 'console.log(6 * 7)'
```

That prints `42`. The `-e` flag (also `--eval`) runs inline JavaScript. Add
`--lang ts` for checked TypeScript. For an interactive session use
`offscript repl` or `offscript repl --lang ts`.

Save this as `app.ts`.

```ts
const greet = (name: string) => `Hello, ${name}!`;
console.log(greet("Offscript"));
```

```sh
offscript app.ts
```

Offscript checks the types and prints `Hello, Offscript!`. You can also use
`offscript run app.ts`. For JavaScript, pass a `.js` script or a `.mjs` module.

Run only code you trust. The CLI can load local files. HTTP handlers can
make outbound requests. Detected Node servers get read-only project files
and a limited environment. Explicit `--node` grants the user's file access
and full environment. See the [trust model](docs/security.md).

### Serve HTTP

Save this as `server.mjs`. It uses the built-in Web APIs and has no package
dependencies.

```js
export default {
  fetch() {
    return new Response("Hello, Offscript!");
  }
};
```

```sh
offscript serve server.mjs
```

Open <http://127.0.0.1:8000/> or run `curl http://127.0.0.1:8000/` in
another terminal. Stop the server with Ctrl+C. To change the address or
use multiple workers, run `offscript serve server.mjs --listen 127.0.0.1:8080 --workers 4`.
Each worker has its own JavaScript state.

Already have a Node HTTP server? Use its production entry directly.
For example, after a standalone Next.js build, run
`offscript serve .next/standalone/server.js --workers 2`. Offscript captures
the app's `listen()` call and serves all workers on one port. Use
`--node` if detection misses the listener or `--fetch` to require a Fetch
handler. Node servers support streaming and WebSocket upgrades. For HTTPS,
add `--tls-cert chain.pem --tls-key key.pem`.
See [framework builds and static assets](docs/node-compat.md#framework-production-builds).

### Use npm packages

Offscript resolves packages already installed in `node_modules`. Use your
project's package manager to install them. For example, run
`npm install hono@4.13.24` and save the following as `api.mjs`.

```js
import { Hono } from "hono";

const app = new Hono();
app.get("/", c => c.json({ ok: true }));
export default app;
```

Run `offscript serve api.mjs` and open <http://127.0.0.1:8000/> to get
`{"ok":true}`. No bundler is required. If a package can't be found, check
that it's installed in the project containing the entry file.

For scripts that use Node.js globals or built-ins such as `process` or
`node:fs`, use `offscript run --node`. See the
[Node.js quickstart](docs/node-compat.md#enable--quickstart)
for an example that reads command-line arguments.

### Updating the CLI

For a direct install, `offscript upgrade` installs the latest stable release.
Use `offscript upgrade --version TAG` for a specific release
or `offscript upgrade --from ./offscript-VERSION-TARGET.tar.gz` for a local
archive with its checksum. Set `OFFSCRIPT_VERSION` to pin a release tag for
installs and upgrades, or `OFFSCRIPT_OFFLINE=1` to require a local archive.
Upgrades replace the running `offscript` executable, following symlinks.
If your Linux installation expects a GNU archive, run
`install.sh` once to switch to the static build. Online updates need curl
or GNU Wget. For minimal images you can copy just the executable.
If a package manager installed Offscript, update it through that manager.

### Help and diagnostics

Run `offscript --help` to list commands or `offscript help serve` for
command-specific options. Run `offscript --version` to identify your build.
For debugging, set `OFFSCRIPT_WASM_BACKTRACE=1` to keep raw engine
errors, including Wasm backtraces when available.

## Platform support

Each Linux release uses a single statically linked executable per
architecture. The same binary runs on Alpine and glibc distributions such
as Ubuntu. It includes musl, so a minimal container can run it without
installing a C library. Choose the archive that matches your CPU.

| Platform | Release target |
| --- | --- |
| Linux x86-64 | `x86_64-unknown-linux-musl`, embedded runtime built for x86-64-v2 |
| Linux ARM64 | `aarch64-unknown-linux-musl` |
| macOS on Apple Silicon | `aarch64-apple-darwin` |

For HTTPS on Linux, Offscript uses the system CA store or an explicitly
configured one. In minimal images without either, it uses bundled Mozilla
roots. See [outbound HTTPS](docs/security.md#outbound-https-on-linux) for
private CAs and updates. Containers still need the appropriate network
and DNS configuration for outbound requests.

There are no Windows or Intel Mac release archives.
`WebAssembly.Suspending` and `WebAssembly.promising` (JSPI) are enabled on
x86-64 Unix. ARM64 provides the WebAssembly JS API without JSPI stack switching.

## How it works

`offscript run` starts eligible JavaScript scripts and explicit ES modules
(`.mjs` or `--module`) in the Tier 0 bytecode interpreter. It counts calls
and compiles hot functions in the background through Wasm GC and Cranelift.
Later calls can use the native code in the same process. Dynamic code from
`eval` and `Function` can also tier up.

`offscript run --node` compiles the initial script or module loader up front.
Eligible functions in loaded modules start in the interpreter and compile as calls accumulate.
This lets a server start without compiling every function in its dependencies.
Use `--link runtime` to compile loaded modules eagerly.

`run` checks TypeScript before execution. Without `--node`, TypeScript
and `.js` entries with static imports or exports compile eagerly.

`offscript serve` starts eligible code in the interpreter after loading
modules and checking any TypeScript. Workers compile hot functions in each
active module. By default, Fetch and Node servers also learn which paths
requests take and recompile eligible modules to put frequently used code
together. Workers can reuse the optimized code across restarts.
Set `OFFSCRIPT_ADAPTIVE=0` to skip this extra pass and keep background
compilation. Cross-module optimization still requires whole-program
compilation. See [HTTP startup and promotion](docs/http-runtime.md#startup-and-promotion).

| Option | `offscript run` | `offscript serve` |
| --- | --- | --- |
| Default | Tier eligible JavaScript and modules loaded with `--node` | Tier eligible source, with whole-program fallback before initialization |
| `--link runtime` | Compile eagerly against the shared runtime | Require the tiered startup path for source |
| `--link whole` | Compile the program together before running | Compile the program together before listening |

Offscript caches compiled code and downloaded runners in
`~/.cache/offscript` on Linux and `~/Library/Caches/offscript` on macOS.
An absolute `XDG_CACHE_HOME` selects `$XDG_CACHE_HOME/offscript` on either
platform. An absolute `OFFSCRIPT_CACHE_DIR` sets the exact directory and
takes precedence. Keep it private to the user running Offscript.

### Compile a native executable

These commands use the files from the quickstart.

```sh
offscript compile app.ts -o ./app
./app

offscript compile --runtime http server.mjs -o ./my-server
./my-server --listen 127.0.0.1:8080 --workers 4
```

The output is one self-contained executable. Offscript automatically picks
the smallest available runtime that supports your program on the target
platform. The build prints the final file size. For HTTP servers, pass
`--gc-heap-mib N` when compiling to set the initial heap per worker
(default 2 MiB).

For cross-compilation, `--target` selects a platform such as
`linux-aarch64` and `--runner PATH` provides that platform's matching binary.
The Linux aliases `linux-x64` and `linux-arm64` select static musl runners.
Without a target, the executable uses the CLI's own platform and linkage.
The CLI can prompt to download a matching release runner.
When distributing an executable, include the release licenses and
`NOTICE` alongside it. See [standalone targets](docs/standalone-targets.md)
and `offscript help compile` for details.

### Import a WebAssembly library

Import a core Wasm module directly from JavaScript or TypeScript. For example,
if `math.wasm` exports an `add(i32, i32) -> i32` function, Offscript infers
its TypeScript signature from the binary.

```ts
import { add } from "./math.wasm";

console.log(add(19, 23)); // 42
```

`offscript compile` includes the module and its native code in the executable.
The [library guide](https://offscript.run/docs/modules/#wasm) builds this example
from C and covers memory and argument types.

### Compile to WebAssembly

```sh
offscript compile --wasm app.ts -o app.wasm
offscript run app.wasm
```

The output is a Wasm GC module with Offscript host imports. Run it with
Offscript, the Rust embedding API or a compatible host that supplies those
imports. A browser or Node.js host needs a JavaScript shim. The file cannot
run directly under stock `wasmtime run` or a generic WASI host. Offscript
ships its own [Wasmtime fork](https://github.com/jeromegn/wasmtime) for
weak references and weak maps over Wasm GC objects.

## Documentation

Browse the [documentation](https://offscript.run/docs/) or start with a task.
You can [run a script](https://offscript.run/docs/run/),
[build a JSON API](https://offscript.run/docs/json-api/),
[package a server](https://offscript.run/docs/compile-server/), or
[embed Offscript in Rust](https://offscript.run/docs/rust/).
The [CLI reference](https://offscript.run/docs/cli/) lists flags and defaults.

For compatibility tables, platform requirements and permissions, see the
[reference guides](docs/README.md#reference).

## Execution modes

| Input | Frontend | Backend & execution |
| --- | --- | --- |
| `.js`, `.mjs` | Oxc | Wasm GC backend for ES2025+ scripts and ES modules (cycles, top-level `await`, `import()`, JSON modules) |
| `.ts`, `.mts` | TypeScript 7 (`tsrs`) | Same backend with guarded type hints and multi-file imports. Use `--no-type-hints` to disable hints. |
| `eval` / `Function` | Oxc | Tier-0 interpreter with background native promotion for hot functions |
| `.wasm` | — | Offscript validates the module from `compile --wasm` and compiles it to native code. |
| `.ts --mode native` | Experimental native subset | Unboxed `f64`, GC structs/arrays and scalar replacement for a single file ([details](#experimental-native-typescript-subset)) |

## Web Platform & Node.js compatibility

- **Web Platform** ([`docs/web-platform.md`](docs/web-platform.md)): built into
  the Wasm GC runtime (no JS polyfills), with lazy globals and dead-group
  stripping — `fetch`/`Request`/`Response`/`Headers`/`FormData`/`Blob`/`File`,
  WHATWG Streams + `CompressionStream`/`DecompressionStream`, pure-Rust Web
  Crypto, `URL`/`URLPattern`, `TextEncoder`/`TextDecoder`, `structuredClone`,
  timers/events/`AbortController`/`MessageChannel`/`performance`, `Intl`
  (ICU4X), `Temporal`, and `WebAssembly`.
- **Node.js** (`--node`, [`docs/node-compat.md`](docs/node-compat.md)): opt-in
  and experimental. Adds 6 globals (`Buffer`, `process`,
  `setImmediate`, `clearImmediate`, `global`, `WebSocket`) and 48 `node:*`/bare
  built-ins (`node:http`, pure-Rust `node:crypto`/`node:zlib`, `node:fs`,
  `node:net`/`node:tls` with STARTTLS, `node:sqlite`, preopen-jailed
  `node:wasi`, `createRequire`). The compatibility suite covers npm packages
  (React 19 / Vue 3 SSR, Hono, Express, Fastify, Drizzle, `pg`, `ioredis`,
  Stripe, OpenAI, Anthropic, `jose`, `@resvg/resvg-wasm`). `--node-compat` is
  accepted as an alias.

The CLI resolves ES modules and CommonJS with static `require` calls.
For outbound HTTP, use `serve` or run a script with `--node`.
The Rust embedding API leaves filesystem, process and network permissions
to the host. See [CLI and library permissions](docs/security.md#library-host-vs-cli-host).

## Build from source

Use the pinned Rust 1.100.0 toolchain. Cargo fetches the exact Wasmtime
fork revision. On x86-64 and ARM64 Linux, the release script defaults to
static musl. Install the [build prerequisites](docs/releasing.md), including
the matching Rust musl target. To build for your local Rust host instead,
set `OFFSCRIPT_RELEASE_TARGET=host`. Run the following in the checkout.

```sh
./scripts/build-release.sh
export PATH="$PWD/target/release:$PATH"
```

The two-stage build embeds the runtimes for scripts, Node.js compatibility
and HTTP. A plain `cargo build --locked --release --bin offscript` compiles
runtimes on first use. See [release packaging](docs/releasing.md).

| Cargo feature | Default | Purpose |
| --- | :---: | --- |
| `http` | yes | `offscript serve`, `compile --runtime http`, and the CLI's outbound `fetch` |
| `jemalloc` | yes | jemalloc native allocator (`--no-default-features` uses the system allocator) |
| `web-crypto` | yes | Pure-Rust Web Crypto (`crypto.subtle`) host services |
| `web-compression` | yes | Pure-Rust `CompressionStream` / `DecompressionStream` (gzip, deflate, deflate-raw, brotli) |
| `node-sqlite` | yes | `node:sqlite` over an in-process VFS |
| `cranelift-x86`, `cranelift-arm64` | yes | Compile for all three release platforms. The host backend is always included. |
| `cranelift-riscv64`, `cranelift-s390x`, `pulley` | no | Enable extra Wasmtime backends for embedding. CLI targets are unchanged. |
| `all-arch` | no | Enable all Wasmtime backends |
| `intl-all-locales` | no | Full locale `Intl` data instead of the default set |
| `intl-segmenter-dictionaries` | no | `Intl.Segmenter` word dictionaries and LSTM models (~4 MB) |

## Embedding in Rust

Choose a [release](https://github.com/jeromegn/offscript/releases) and replace
`RELEASE_COMMIT_SHA` with its full commit SHA in `Cargo.toml`. The release
notes include the complete `offscript` line. Pinning the commit keeps the SDK
at that revision even if someone moves the tag.

```toml
[dependencies]
anyhow = "1"
offscript = { git = "https://github.com/jeromegn/offscript.git", rev = "RELEASE_COMMIT_SHA" }
```

See the [Rust embedding guide](https://offscript.run/docs/rust/) for setup.
Offscript re-exports its Wasmtime fork as `offscript::wasmtime`.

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
`offscript::embedding::link`. For filesystem and network I/O,
delegate to or wrap the CLI's own implementations,
`offscript::embedding::{StdFs, StdDns, HttpFetch, StdEnv}` — for example
`StdFs::rooted(jail_dir)` for a filesystem confined to one directory
([Web hooks](docs/web-platform.md#embedder-hooks),
[Node hooks](docs/node-compat.md#embedding-host-integration)).

### Availability on crates.io

We've reserved [`offscript` on crates.io](https://crates.io/crates/offscript).
The SDK uses patched forks of Wasmtime, Oxc and `wasm-tools`, a pinned
revision of `tsrs` and several local crates. Publishing the SDK there would
require maintaining separate registry packages for those dependencies.
For now, we distribute the Rust SDK through Git and the CLI through GitHub Releases.

## Experimental: Native TypeScript subset

> **Experimental.** Offscript checks TypeScript and uses its JavaScript
> backend by default. Pass `--mode native` to opt into this subset.

`offscript run --mode native kernel.ts` compiles a small, strictly proven
single-file numeric and record subset of TypeScript directly to unboxed `f64`,
native Wasm GC `struct`/`array` types, and scalar-replaced locals with no
dynamic object overhead. Unsupported constructs produce compile-time errors. See the
[native TypeScript guide](docs/native-typescript.md).

The longer-term direction is hybrid compilation: statically proven hot paths
compiled natively while the rest of a TypeScript program runs on the general
engine. Today the default TypeScript mode already feeds TypeScript 7 types into
the JavaScript backend as runtime-guarded hints.

## Conformance & benchmarks

### Test262

| Selection | Date | Files | Passing variants | Pass rate |
| --- | --- | ---: | ---: | ---: |
| **Standard ECMAScript** (`core` + `annexB`) | January 1, 2027 | 47,792 | **91,698 / 91,698** | **100%** |
| All six scopes (+ `intl402`, `staging`, `harness`, `proposals`) | December 20, 2026 | 53,616 | 98,174 / 102,994 | 95.32% |

Both runs used the same Test262 revision, the structured adapter and an optimized
GNU/Linux x86-64 test binary. The [standard run](bench/results/32316a823/test262.json)
tested the source of `32316a823`. The standard set includes Temporal, except for its
Intl tests. It does not cover Node.js or web APIs.

The [run with all six scopes](bench/results/44f0dd5a3/test262.json) used
`44f0dd5a3`, when 46 standard variants still failed. We have not repeated it since.
Unsupported tests and timeouts count as failures.

### Benchmarks

The [benchmarks](docs/benchmarks.md) cover server-side rendering,
[standalone HTTP](docs/benchmarks.md#standalone-http),
[executable size](docs/benchmarks.md#executable-size), JavaScript performance,
startup and [memory for 100 sandboxes](docs/benchmarks.md#memory-for-100-sandboxes).
The [benchmark index](bench/README.md) links to the samples and reproduction steps for each test.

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
