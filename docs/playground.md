# Browser playground

The [landing page](../site/index.html) runs single JavaScript scripts on
the visitor’s device. Serve the contents of [site/](../site/) together over
HTTP or HTTPS. The playground has no compilation service. To try it locally,
run this command from the repository root and open
[the playground](http://127.0.0.1:8000/#playground).

```sh
python3 -m http.server --bind 127.0.0.1 --directory site 8000
```

Choose a sample, edit it and click **Run** or press Ctrl+Enter (⌘+Enter
on macOS). **Stop** terminates a running script. Switching samples preserves
your edits for the page visit. **Reset** restores the selected example.

## Execution and limits

The first run loads a gzip-compressed copy of the Rust compiler (about
7 MiB). The [worker](../site/playground-worker.js) feeds it UTF-8 source
through WASI stdin. The compiler emits a Wasm GC module with the selected
script’s function source embedded. The browser compiles that module and
the worker supplies its host functions. This demonstrates whole-program
compilation. The CLI’s background tiering and native code cache are separate.

The page keeps one compiled compiler module for subsequent runs and drops
it on pagehide. Each run gets a fresh worker, compiler instance and guest
instance. Source and output stay in the browser. The script has console
output, UTC dates and a subset of Offscript’s host APIs. Use the CLI for
TypeScript, imports, dynamic compilation, timers, files, networking and
internationalization. The worker runs a single turn and drains promise
jobs. It does not deliver finalizers. Weak collection entries attached to
live keys may be retained until the end of that run.

The editor accepts 16,384 UTF-16 code units. The worker caps compiled
output at 16 MiB and console output at 64 KiB. The page stops a run
after 30 seconds including download time. The compiler has a 16 MiB stack
and up to 512 MiB of linear memory. This limit excludes browser and guest
allocations. Large scripts can still exhaust tab memory.

## Static hosting

Serve both JavaScript files with a JavaScript MIME type. Serve
`offscript-compiler.wasm.gz` as an ordinary gzip file or with
`Content-Encoding: gzip`. The worker handles either form. Keep the compiler,
worker and page at the same origin and update them together. Browsers need
Web Workers, gzip decompression and support for the emitted Wasm GC and
exception handling instructions. Opening the HTML as a local file disables Run.

## Rebuild and verify

The checked-in compiler lets you deploy the static directory without
installing Rust. To update it, use the project’s Linux agent environment
with the pinned Rust toolchain, gzip and cached dependencies for the
[WASI compiler workspace](../crates/unikernel-compiler-wasm/Cargo.toml).
The [build script](../scripts/build-playground.sh) uses the locked,
offline agent wrapper and compresses the [compiler entry point](../crates/unikernel-compiler-wasm/examples/playground.rs)
without timestamps or file names.

```sh
rustup target add wasm32-wasip1
scripts/build-playground.sh
```

The [browser test](../scripts/test-playground.cjs) uses Playwright’s request
interception to run the actual static files without a web server. With
Node.js and Chromium on PATH, install the test dependency outside the checkout.

```sh
deps=$(mktemp -d)
npm install --prefix "$deps" --ignore-scripts playwright-core@1.66.1
CHROMIUM="$(command -v chromium)" NODE_PATH="$deps/node_modules" node scripts/test-playground.cjs
```
