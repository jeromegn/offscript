# Browser playground

The [landing page](../site/index.html) checks and runs TypeScript on
the visitor’s device. Serve the contents of [site/](../site/) together over
HTTP or HTTPS. The playground uses only static files. To try it locally,
run this command from the repository root and open
[the playground](http://127.0.0.1:8000/#playground).

```sh
python3 -m http.server --bind 127.0.0.1 --directory site 8000
```

Choose a TypeScript sample, edit it and click **Run** or press Ctrl+Enter
(⌘+Enter on macOS). Syntax highlighting follows the site’s light or dark
theme. Use Tab to indent and Escape then Tab to leave the editor. **Stop**
terminates a running script. Switching samples preserves your edits for the
page visit.

## Execution and limits

The first run downloads two compressed Wasm modules in parallel (about
5 MiB total). The [worker](../site/playground-worker.js) uses Offscript’s
TypeScript checker and script declarations. A type error stops the run
and appears in the output pane. For a valid script, the checker emits
JavaScript with types removed. Offscript then prepares Tier 0 bytecode,
including nested functions, for the [shared interpreter](../src/units/standalone.rs).
The browser compiles the two fixed Wasm modules once per page visit.
Editing the script requires no new Wasm module. Execution stays in Tier 0
for the entire run. Use the CLI to try background optimization.

The page keeps both modules until it receives `pagehide`. Each run gets a
fresh worker, checker instance and interpreter instance. The time shown
beside the output includes worker startup, any downloads, type checking,
bytecode preparation and execution. Source and output stay in the browser.

The playground accepts one script with console output and UTC dates. It
runs a single turn and drains promise jobs. Use the CLI for modules,
dynamic compilation, timers, files, networking, internationalization and
features that require a higher tier. The worker does not deliver finalizers.
Weak collection entries attached to live keys may last until the run ends.

The editor accepts 16,384 UTF-16 code units. The worker caps the script
record at 16 MiB and console output at 64 KiB. The page stops a run
after 30 seconds including download time. The checker has a 16 MiB stack
and up to 512 MiB of linear memory. This limit excludes browser and guest
allocations. Large scripts can still exhaust tab memory.

## Static hosting

Serve `.js` files with a JavaScript MIME type and `base.css` as `text/css`. Serve
`offscript-compiler.wasm.gz` and `offscript-runtime.wasm.gz` as ordinary gzip
files or with `Content-Encoding: gzip`. The worker handles either form.
Keep both modules, the worker and the page at the same origin and update
them together. Browsers need Web Workers, gzip decompression and support
for the emitted Wasm GC and exception handling instructions.
Opening the HTML as a local file disables Run.

## Rebuild and verify

The checked-in modules let you deploy the static directory without
installing Rust. To update them, use the project’s Linux agent environment
with the pinned Rust toolchain, gzip and cached dependencies for the
[WASI compiler workspace](../crates/unikernel-compiler-wasm/Cargo.toml).
The [build script](../scripts/build-playground.sh) uses the locked,
offline agent wrapper to build the [checker](../crates/unikernel-compiler-wasm/examples/playground.rs)
and [interpreter](../examples/playground_runtime.rs), then compresses both
without timestamps or file names.

```sh
rustup target add wasm32-wasip1
scripts/build-playground.sh
```

The [browser test](../scripts/test-playground.cjs) checks the docs, installer
and playground using Playwright’s request interception to load the static
files without a web server. With
Node.js and Chromium on PATH, install the test dependency outside the checkout.

```sh
deps=$(mktemp -d)
npm install --prefix "$deps" --ignore-scripts playwright-core@1.66.1
CHROMIUM="$(command -v chromium)" NODE_PATH="$deps/node_modules" node scripts/test-playground.cjs
```
