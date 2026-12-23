# Standalone executable targets

Run `offscript --version` to see your CLI's target. By default,
`offscript compile` builds offline for that target. The result is one
executable you can copy to another machine with a compatible CPU.

```sh
offscript compile app.ts -o ./app
./app
```

## Choose a runner

The build summary reports which runner is inside your executable.

- **Compact** loads the program's native code directly. It omits the compiler.
  Compact servers use a 2 MiB initial GC heap per worker.
- **Full** includes the compiler and can recompile the bundled Wasm if the
  CPU or initial heap differs. Offscript uses it for Node.js compatibility,
  imported Wasm libraries, and programs whose requirements it cannot establish.
- **Custom** uses the binary you supply with `--runner PATH`.

To keep the fallback when deploying to different CPUs, or to use a different
`--gc-heap-mib` at startup, build with the full runner.

```sh
offscript compile --full-runner --runtime http server.ts -o ./server
./server --gc-heap-mib 8
```

The installer places `offscript-runner-script` and `offscript-runner-http`
next to the CLI. Each CLI checks the selected file against the SHA-256 recorded
at build time. If it is missing or mismatched, the CLI uses the full runner.
Only the build machine needs these files.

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
binary of the same Offscript version. You can pass a path directly, even
when the destination uses a different architecture.

```sh
offscript compile app.ts --target linux-arm64 --runner ./arm64/offscript -o ./app-arm64
```

For another target, the compiler looks for `$OFFSCRIPT_RUNNER_DIR/offscript-TRIPLE`
and then checks its versioned runner cache. The GNU and musl entries are
separate.

If a release runner is missing, the CLI asks before downloading it from
GitHub Releases. In a script, use `--yes` to allow downloads or set
`OFFSCRIPT_OFFLINE=1` to require a local runner. Downloads need `curl`
and `tar`. Offscript checks the archive's SHA-256 before caching the binary.
