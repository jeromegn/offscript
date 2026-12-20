#!/usr/bin/env bash
# Build the browser compiler from the compiler workspace with its WASI patches.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
# The browser worker has no compiler thread. Match the native compiler's
# 16 MiB stack, and bound the compiler's linear memory to 512 MiB.
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C link-arg=-zstack-size=16777216 -C link-arg=--max-memory=536870912 -C strip=symbols --remap-path-prefix=$root=/offscript --remap-path-prefix=$HOME=/build"
export OFFSCRIPT_AGENT_BUILD_MEMORY_MAX="${OFFSCRIPT_AGENT_BUILD_MEMORY_MAX:-16G}"
(
  cd crates/unikernel-compiler-wasm
  ../../scripts/agent-cargo.sh build --target wasm32-wasip1 --example playground
)
wasm=target/wasm32-wasip1/test262/examples/playground.wasm
asset=site/offscript-compiler.wasm.gz
temp="$(mktemp "$asset.XXXXXX")"
trap 'rm -f "$temp"' EXIT
gzip -9cn "$wasm" > "$temp"
chmod 644 "$temp"
mv "$temp" "$asset"
wc -c "$wasm" "$asset"
