# Standalone executable targets

Run `offscript --version` to see your CLI's target. By default,
`offscript compile` builds offline for that target. The result is one
executable you can copy to another machine with a compatible CPU.

```sh
offscript compile app.ts -o ./app
./app
```

## What goes into the executable

Offscript packages native code with the smallest available runtime that
supports the program. The size printed by `offscript compile` includes both.
With `--node`, Offscript checks your code and its dependencies. A script
that only logs a message can use the same runtime as plain JavaScript.
A tool that reads `process.argv` or uses `node:fs` can ship with
Node.js support and leave the compiler behind. Dynamic WebAssembly, imported
Wasm libraries and code whose requirements are unclear keep the compiler.

A server that may reach `crypto` gets an HTTP runtime with
[Web Crypto](web-platform.md), which is about 5 MiB larger. The compiler
decides this conservatively. For example, any use of `this` in the server or
its dependencies counts.

HTTP executables start with a 2 MiB heap per worker by default. Set the
initial size at compile time so the native code matches the server settings.

```sh
offscript compile --runtime http --gc-heap-mib 8 server.ts -o ./server
./server
```

Keep `offscript-runner-script`, `offscript-runner-http`,
`offscript-runner-http-crypto` and `offscript-runner-node` beside the CLI
on the build machine. Offscript checks each runtime against the SHA-256
digest embedded in the target CLI. Missing or mismatched files can increase
the executable size. The destination needs only the resulting executable.

## Choose a platform

Use a platform name or its full target triple with `--target`.

| Platform | Aliases | Release runner |
| --- | --- | --- |
| Linux x86-64 | `linux-x64`, `linux-x86_64` | `x86_64-unknown-linux-musl` |
| Linux ARM64 | `linux-arm64`, `linux-aarch64` | `aarch64-unknown-linux-musl` |
| Apple Silicon | `macos-arm64`, `macos-aarch64`, `darwin-arm64` | `aarch64-apple-darwin` |

Both Linux targets use static musl runners. The x86-64 release uses
x86-64-v2 for precompiled code. For Apple Silicon output created on Linux,
sign the executable on macOS before running it.

```sh
offscript compile app.ts --target linux-arm64 -o ./app-arm64
offscript compile app.ts --target macos-arm64 -o ./app-mac
# On macOS
codesign --force --sign - ./app-mac
```

The CPU presets `baseline` (default), `native`, `x86-64-v2` and `x86-64-v3`
keep the current CLI's platform. In particular, compiling with a GNU build
from source produces a GNU executable by default. Use a Linux platform name
above for static output. The exact triples `x86_64-unknown-linux-gnu` and
`aarch64-unknown-linux-gnu` remain available with matching local or cached
runners.

## Supply a runner offline

A runner is the Offscript CLI binary for the destination. Choose a trusted
binary of the same Offscript version. Extract the destination release
archive into its own directory and point `--runner` at its CLI. Leave the
runtime files alongside it so the compiler can use them without executing
the destination CLI.

```sh
offscript compile app.ts --target linux-arm64 --runner ./arm64/offscript -o ./app-arm64
```

For another target, the compiler looks for `$OFFSCRIPT_RUNNER_DIR/offscript-TRIPLE`
and then checks its versioned runner cache. The GNU and musl entries are
separate.

If a release runner is missing, the CLI asks before downloading it from
GitHub Releases. In a script, use `--yes` to allow downloads or set
`OFFSCRIPT_OFFLINE=1` to require a local runner. Downloads need `curl`
and `tar`. Offscript checks the archive's SHA-256 before caching the CLI and its runtime files.
