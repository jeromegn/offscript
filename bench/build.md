# Build the benchmark binaries

For an installed CLI, skip to [the benchmark index](README.md#setup).
The published CLI used the optimized `test262` Cargo profile with embedded
runtimes on Linux x86-64. The profile name selects compiler settings.
These commands do not run the conformance suite.

Use the [Rust and musl prerequisites](../docs/releasing.md#build-prerequisites),
GNU make, Bash, `taskset`, `flock` and a systemd user session. The
[build wrapper](../scripts/agent-cargo.sh) uses the pinned Rust toolchain
and an offline cache. Fetch dependencies once before building.

## Environment

Run in the source checkout you want to measure. The commands use the
host’s allowed CPUs. On a shared build host keep its existing slot directory.

```bash
if [[ ! -d /data/ferro-agents ]]; then
  export OFFSCRIPT_AGENT_ROOT="${OFFSCRIPT_AGENT_ROOT:-$HOME/.cache/offscript-agents}"
fi
export OFFSCRIPT_AGENT_CPUS="${OFFSCRIPT_AGENT_CPUS:-$(awk '/Cpus_allowed_list/ {print $2}' /proc/self/status)}"
export OFFSCRIPT_AGENT_BUILD_MEMORY_MAX=26G
export OFFSCRIPT_BUILD_REVISION="$(git rev-parse HEAD)"
export CC_x86_64_unknown_linux_musl="${CC_x86_64_unknown_linux_musl:-musl-gcc}"
target=x86_64-unknown-linux-musl
rustup target add --toolchain 1.100.0 "$target"
scripts/agent-cargo.sh fetch --locked
```

If `musl-gcc` cannot find `linux/random.h`, expose just the Linux headers
as in [the release build](../scripts/build-release.sh). On NixOS, use the
compiler of `nixpkgs#pkgsStatic.stdenv.cc`, which includes them. Set
`CC_x86_64_unknown_linux_musl` to its `bin/x86_64-unknown-linux-musl-gcc`
and put `make` and `cmake` on `PATH`.

```bash
headers="$PWD/target/bench-kernel-headers"
mkdir -p "$headers"
ln -sfn /usr/include/linux /usr/include/asm-generic "/usr/include/$(gcc -print-multiarch)/asm" "$headers/"
export CFLAGS_x86_64_unknown_linux_musl="-isystem$headers"
```

## Standalone runtimes

For the [standalone measurements](results/302ec3fc4/README.md), build the
compiler-free runtimes separately and place them next to the CLI. Use
GNU binutils to compress debug data while keeping the symbol tables.
Omit `http-crypto` or `node` from the loop for revisions whose
`crates/runner/Cargo.toml` lacks that feature. Skip this step for older
revisions without `crates/runner`.

```bash
unset OFFSCRIPT_BUILD_REVISION
scripts/agent-cargo.sh fetch --locked --manifest-path crates/runner/Cargo.toml
export OFFSCRIPT_COMPACT_RUNNER_DIR="$PWD/target/$target/test262"
for kind in script http http-crypto node; do
  features=()
  if [[ $kind != script ]]; then features=(--features "$kind"); fi
  scripts/agent-cargo.sh build --target "$target" --manifest-path crates/runner/Cargo.toml "${features[@]}"
  objcopy --compress-debug-sections=zlib-gabi "$OFFSCRIPT_COMPACT_RUNNER_DIR/offscript-runner" \
    "$OFFSCRIPT_COMPACT_RUNNER_DIR/offscript-runner-$kind"
done
```

## CLI

Build a bootstrap executable, then use it to embed the baseline script and
HTTP runtimes. Use the same target for both builds.

```bash
export OFFSCRIPT_BUILD_REVISION="$(git rev-parse HEAD)"
scripts/agent-cargo.sh build --target "$target" --features http --bin offscript
export CLI="$PWD/target/$target/test262/offscript"
cp "$CLI" target/bench-bootstrap
OFFSCRIPT_PRECOMPILE_BIN="$PWD/target/bench-bootstrap" \
OFFSCRIPT_PRECOMPILE_CONFIGS=cli,http \
OFFSCRIPT_PRECOMPILE_TARGET=baseline \
OFFSCRIPT_PRECOMPILE_RUNTIMES=script,script+host_fetch+node_compat \
scripts/agent-cargo.sh build --target "$target" --features http,embed-precompiled-runtimes --bin offscript
"$CLI" --version
sha256sum "$CLI"
```

## Matching the recorded revision

The published standalone HTTP and executable size samples used
[`302ec3fc4`](https://github.com/jeromegn/offscript/commit/302ec3fc4), and the
others [`add7e35ac`](https://github.com/jeromegn/offscript/commit/add7e35ac).
Build the CLI, runners, load generator and memory host in a checkout of
that revision, which includes the benchmark drivers. Leave `CLI` pointing
at its absolute path if you run the drivers from another checkout. Compare
the recorded hashes of [`302ec3fc4`](results/302ec3fc4/README.md) or
[`add7e35ac`](results/add7e35ac/README.md).

For the [December 20 samples](results/a67390f01/), build [`a67390f01`](https://github.com/jeromegn/offscript/commit/a67390f01)
instead. Its drivers and memory probe were checked in *after* that
revision. To build the matching Rust host, run the following in the older
checkout, then follow the [memory benchmark instructions](tenants/README.md).

```sh
git show v0.1.1:examples/tenant_memory.rs > examples/tenant_memory.rs
```

Compiler, linker and system-library differences can change binary hashes.
