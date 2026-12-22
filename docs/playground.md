# Browser playground

The [playground](../site/playground/index.html), [landing page](../site/index.html)
and runnable guide examples check and run TypeScript on the visitor’s device.
Serve the contents of [site/](../site/) together over
HTTP or HTTPS. The playground uses only static files. To try it locally,
run this command from the repository root and open
[the playground](http://127.0.0.1:8000/playground/).

```sh
python3 -m http.server --bind 127.0.0.1 --directory site 8000
```

Choose a TypeScript sample, edit it and click **Run** or press Ctrl+Enter
(⌘+Enter on macOS). Syntax highlighting follows the site’s light or dark
theme. Use Tab to indent and Escape then Tab to leave the editor. **Stop**
terminates a running script. Switching samples preserves your edits for the
page visit.

## Virtual projects

Use the [full editor](../site/project-editor.js) or click **Edit** in a
guide. The form sends the static host only `?edit=1`. The URL fragment
carries the displayed files, selected file, entry point, mode and run
settings. The editor opens that snapshot without fetching the guide or
using browser storage. Opening the URL in another tab or reloading restores
the original example. Changes last for the page visit. Use **Run** to
execute the code. Add files with **+ File** and choose the **Entry** file
to run.

The homepage editor handles a single script. Its private draft transfers
through session storage and is removed when the full editor reads it.

- **Script** runs local modules, JSON imports and compatible npm packages.
  Try the [modules guide](guides/modules.html) or the
  [Web APIs example](guides/web-apis.html). Use an `.mjs` entry for
  standalone Web APIs. The project runtime includes `URLPattern`,
  `structuredClone`, `crypto.getRandomValues`, `crypto.randomUUID` and
  SHA-256 for `crypto.subtle.digest`. Other Web Crypto operations require the CLI.
  The [encoding example](guides/encoding.html) uses compression streams.
  Choose `gzip`, `deflate` or `deflate-raw`. Each run can have four active
  streams and produce up to 4 MiB of combined codec output.
- **Node.js** adds a [subset of Node APIs](../site/playground-node/).
  It supplies virtual files under `/work`, arguments and environment
  variables, `Buffer`, POSIX paths, file URLs, `parseArgs`, SHA-256 and
  in-memory SQLite. It displays written files as UTF-8 text. Each run
  starts from the editor files and discards its writes and databases.
  The virtual filesystem allows 64 KiB of changes across 128 files.
  SQLite runs in its own 8 MiB Wasm instance, loaded on first import.
- **HTTP** passes one request to the default export's `fetch` method
  or to a default function. The [adapter](../site/playground-http/index.js)
  uses Offscript's Request, Response and stream implementations. Change
  the method, URL, headers or body and press **Send**. URLs resolve against
  `http://127.0.0.1:8000/` with no network connection. Response headers
  and body each have a 64 KiB limit. HTML displays as text.

In **Node.js** and **HTTP**, select an **Upstream** file to handle fetch
requests to `http://127.0.0.1:8081` in the same guest. The [fetch
guide](guides/fetch.html) includes both sides. Other origins are unavailable.
The project runtime advances a virtual clock to each pending timer and
drains promise jobs between callbacks. Each run allows 1,024 timer
registrations. HTTP execution ends when the response finishes.

## Dependencies

The [project linker](../site/playground-project.js) discovers static imports
and literal `require` calls. It resolves project files and local
`node_modules` before looking up missing packages. Open **Packages** to
see resolved versions or enter pins, one per line, such as `hono@4.13.24`.

On Run, the [installer](../site/playground-packages.js) requests public
package names, versions and dependencies from `registry.npmjs.org`. Avoid
private package names. Editor source, environment values and HTTP bodies
stay in the browser. Guest scripts cannot make network requests.
The installer checks registry SHA-512 integrity before unpacking and
skips install scripts, optional dependencies and native add-ons. Use
pure JS packages with static imports and common version ranges. Support
for package exports, CommonJS and Node built-ins is partial.

IndexedDB keeps up to 64 compressed archives or 32 MiB with their version
pins. A cached range or tag stays pinned until eviction or clearing site
data. Use an exact version to select a different release. The worker
retains one unpacked package tree up to 6 MiB. An installation can contain
24 packages and up to 16 MiB of source. If browser storage is unavailable,
the installer can still download packages.

## Execution and limits

The dedicated page prepares the TypeScript checker and the interpreter
for the example it opens. The default script needs about 5 MiB compressed.
Projects use a larger interpreter, the [esbuild Wasm linker](../site/vendor/esbuild/)
and a 57 KiB [compression module](../crates/unikernel-compiler-wasm/examples/playground_codec.rs).
Only runs that use compression instantiate the codec. [SQLite](../site/vendor/sqlite/)
adds about 406 KiB only when imported. Guides and the homepage load tools
on demand.

The [worker](../site/playground-worker.js) checks original project sources
using [Offscript's TypeScript checker](../src/units/standalone/project.rs).
It checks local types and host declarations and treats npm imports as
`any`. The linker strips types and emits one classic script. Offscript
turns the result into bytecode and runs it in a fresh
[Tier 0 interpreter](../src/units/standalone.rs). Project and package
code never run as host JavaScript. Each execution drains promise jobs.
Use the CLI for real file and network access, wall-clock timers, dynamic compilation,
internationalization and higher tiers. Browser dates use UTC, finalizers
are skipped and weak collection entries can last until the run ends.

The displayed total excludes worker startup, downloads, npm installation
and one-time preparation of the tools. Readiness probes use fixed inputs
before timing a user's script. Browser optimizations can still affect
individual timings.

- **Check + bytecode** measures linking, type checking and bytecode generation.
- **Initialize** creates a guest, copies bytecode and inputs, and starts the runtime.
- **Execute** covers the script, console output and promise jobs.

Each edit gets a new TypeScript program. The worker can reuse one compiler
instance and up to 96 parsed ES and decorator declaration files. It discards
the instance after a trap or if its linear memory exceeds 64 MiB. User
declarations, global augmentations and references trigger a full declaration
check. Each execution still gets a fresh guest.

The worker reuses the last checked record up to 1 MiB when code and
dependency requirements match. Changing request data, arguments or the
environment alone preserves this cache. Stop, timeout and 60 seconds of
inactivity discard the worker. The [runner](../site/runner.js) releases
compiled modules on page exit.

Use up to 32 files and 16,384 UTF-16 code units per file. Keep serialized
editor projects within 128 Ki characters. The linked script is capped at
768 Ki characters, bytecode records at 16 MiB and console output at 64 KiB.
The page stops a run after 30 seconds including download time. The checker
has a 16 MiB stack and up to 512 MiB of linear memory. Browser and guest
allocations are additional. Large scripts can still exhaust tab memory.

## Static hosting

Use HTTPS or localhost for npm integrity checks. Serve the entire
`site/` tree, including subdirectories, from one origin. Serve `.js` as
JavaScript, `.css` as CSS and `.wasm.gz` as ordinary gzip files or with
`Content-Encoding: gzip`. Keep the modules, worker and page in sync.
Browsers need Web Workers, gzip decompression, Wasm GC and Wasm exception
handling. Opening a page as a local file disables Run.

## Rebuild and verify

The checked-in modules let you deploy the static directory without
installing Rust. To update them, use the project’s Linux agent environment
with the pinned Rust toolchain, gzip and cached dependencies for the
[WASI compiler workspace](../crates/unikernel-compiler-wasm/Cargo.toml).
The [build script](../scripts/build-playground.sh) uses the locked,
offline agent wrapper to build the [checker](../crates/unikernel-compiler-wasm/examples/playground.rs)
and [interpreters](../examples/playground_runtime.rs) along with the stream
codec, then compresses them
without timestamps or file names.

```sh
rustup target add wasm32-wasip1
scripts/build-playground.sh
```

The [browser test](../scripts/test-playground.cjs) checks the docs, installer
and playground using Playwright’s request interception to load the static
files without a web server. With
Node.js 24 and Chromium on PATH, install the test dependency outside the checkout.

```sh
deps=$(mktemp -d)
npm install --prefix "$deps" --ignore-scripts playwright-core@1.66.1
export CHROMIUM="$(command -v chromium)" NODE_PATH="$deps/node_modules"
node scripts/test-playground-node.cjs
node scripts/test-playground-http.cjs
node scripts/test-playground-sqlite.cjs
node scripts/test-playground-packages.cjs
node scripts/test-playground.cjs
```

The default checks use local files, including mock npm archives. To exercise
real downloads, all runnable guides, automatic dependency discovery and
IndexedDB reuse with the registry subsequently blocked, run both live checks.

```sh
node scripts/test-playground-packages.cjs --live
node scripts/test-playground.cjs --live
```
