#!/usr/bin/env bash
# Regenerate the fixed modules used by the optional sandbox-tier0 SDK.
# Requires the pinned toolchain's wasm32-wasip1 target and gzip.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
export OFFSCRIPT_AGENT_BUILD_MEMORY_MAX="${OFFSCRIPT_AGENT_BUILD_MEMORY_MAX:-16G}"
(
  export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C link-arg=-zstack-size=16777216 -C link-arg=--max-memory=536870912 -C strip=symbols --remap-path-prefix=$root=/offscript --remap-path-prefix=$HOME=/build"
  cd crates/unikernel-compiler-wasm
  ../../scripts/agent-cargo.sh build --target wasm32-wasip1 \
    --example sandbox_compiler --example sandbox_eval
)
work="$(mktemp -d target/.sandbox.XXXXXX)"
trap 'rm -rf "$work"' EXIT
scripts/agent-cargo.sh run --example playground_runtime -- --sandbox "$root/$work/interpreter.wasm"
gzip -9cn target/wasm32-wasip1/test262/examples/sandbox_compiler.wasm > "$work/compiler.wasm.gz"
gzip -9cn target/wasm32-wasip1/test262/examples/sandbox_eval.wasm > "$work/eval.wasm.gz"
gzip -9cn "$work/interpreter.wasm" > "$work/interpreter.wasm.gz"
mv "$work/"*.wasm.gz src/sandbox/wasm/
wc -c src/sandbox/wasm/*.wasm.gz
