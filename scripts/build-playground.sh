#!/usr/bin/env bash
# Build the browser TypeScript checker and its matching Tier 0 interpreter.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
# The browser worker has no compiler thread. Match the native compiler's
# 16 MiB stack, and bound the compiler's linear memory to 512 MiB.
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C link-arg=-zstack-size=16777216 -C link-arg=--max-memory=536870912 -C strip=symbols --remap-path-prefix=$root=/offscript --remap-path-prefix=$HOME=/build"
export OFFSCRIPT_AGENT_BUILD_MEMORY_MAX="${OFFSCRIPT_AGENT_BUILD_MEMORY_MAX:-16G}"
(
  cd crates/unikernel-compiler-wasm
  ../../scripts/agent-cargo.sh build --target wasm32-wasip1 --example playground --example playground_codec
)
work="$(mktemp -d site/.playground.XXXXXX)"
trap 'rm -rf "$work"' EXIT
scripts/agent-cargo.sh run --example playground_runtime -- "$root/$work/runtime.wasm" "$root/$work/project.wasm"
gzip -9cn target/wasm32-wasip1/test262/examples/playground.wasm > "$work/offscript-compiler.wasm.gz"
gzip -9cn target/wasm32-wasip1/test262/examples/playground_codec.wasm > "$work/offscript-codec.wasm.gz"
gzip -9cn "$work/runtime.wasm" > "$work/offscript-runtime.wasm.gz"
gzip -9cn "$work/project.wasm" > "$work/offscript-project.wasm.gz"
chmod 644 "$work/"*.wasm.gz
mv "$work/"*.wasm.gz site/
wc -c site/offscript-{compiler,runtime,project,codec}.wasm.gz
