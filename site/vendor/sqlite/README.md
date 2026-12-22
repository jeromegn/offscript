# SQLite in the playground

The worker loads the unmodified WebAssembly binary from
[`@sqlite.org/sqlite-wasm` 3.55.0-build1](https://www.npmjs.com/package/@sqlite.org/sqlite-wasm/v/3.55.0-build1).
SQLite is [public domain](https://sqlite.org/copyright.html). The package
includes its [license](LICENSE.md) and records an Emscripten 6.0.13 build.
The [Emscripten](LICENSE-emscripten) and [musl](LICENSE-musl) notices are here too.

[The worker](../../playground-sqlite.js) calls the SQLite C API directly.
Only the compiled module survives a run. A fresh instance has 8 MiB of
fixed linear memory, no filesystem, and no network. Each call allows
about one million VM instructions and up to 60,000 UTF-16 code units of
JSON in either direction. Each run allows eight open databases and
128 prepared statements, including cached queries. The [guest
adapter](../../playground-node/sqlite.js) supports `:memory:` databases,
SQL text, positional and named parameters, and tagged queries.
Values may be null, finite numbers, strings or byte views.

## Reproduce the checked-in files

From the repository root, run with GNU gzip and tar. Verify the release
archive before extracting the two package files. No npm install scripts run.

```sh
set -eu
tmp=$(mktemp -d)
vendor=site/vendor/sqlite
curl -fsSL https://registry.npmjs.org/@sqlite.org/sqlite-wasm/-/sqlite-wasm-3.55.0-build1.tgz -o "$tmp/package.tgz"
echo "cb8a26df81c9f9673922d58c09af23454ca6c38a4f0910db09ce38d5f3c1cacb  $tmp/package.tgz" | sha256sum -c -
tar -xzf "$tmp/package.tgz" -C "$tmp" package/dist/sqlite3.wasm package/LICENSE.md
cp "$tmp/package/LICENSE.md" "$vendor/"
gzip -9cn "$tmp/package/dist/sqlite3.wasm" > "$vendor/sqlite3.wasm.gz"
sdk=https://raw.githubusercontent.com/emscripten-core/emscripten/6.0.13
curl -fsSL "$sdk/LICENSE" -o "$tmp/LICENSE"
curl -fsSL "$sdk/system/lib/libc/musl/COPYRIGHT" -o "$tmp/COPYRIGHT"
echo "620a78084fc7ca97c0b5dea9abf891f3ffcadfdbf305276f099c9c4e12fc1d86  $tmp/LICENSE" | sha256sum -c -
echo "b870108ec5e7790e9f9919064f1b9421d62d5f9b0e6c230c6adf7ea2da62e97b  $tmp/COPYRIGHT" | sha256sum -c -
sed 's/[[:blank:]]*$//; ${/^$/d;}' "$tmp/LICENSE" > "$vendor/LICENSE-emscripten"
cp "$tmp/COPYRIGHT" "$vendor/LICENSE-musl"
node scripts/test-playground-sqlite.cjs
```

When updating the binary, check the Wasm imports, memory and exports.
The direct binding requires SQLite progress callbacks and a build with
loadable extensions omitted.
