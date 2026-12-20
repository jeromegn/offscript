# Standalone executable targets

Run `offscript --version` to see the target of your CLI. By default,
`offscript compile` reuses that executable as the runner. The Linux
release CLI produces static executables, so building for the same machine
works offline.

```sh
offscript compile app.ts -o ./app
./app
```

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

Without `--runner`, the compiler reuses its own executable on an exact
target match. Otherwise it looks for `$OFFSCRIPT_RUNNER_DIR/offscript-TRIPLE`
and then checks its versioned runner cache. The GNU and musl entries are
separate.

If a release runner is missing, the CLI asks before downloading it from
GitHub Releases. In a script, use `--yes` to allow downloads or set
`OFFSCRIPT_OFFLINE=1` to require a local runner. Downloads need `curl`
and `tar`. Offscript checks the archive's SHA-256 before caching the binary.
