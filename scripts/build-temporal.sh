#!/usr/bin/env bash
# Rebuild src/temporal.wasm, the Temporal engine that src/regex_engine.rs links
# into compiled programs that can reach Temporal (docs/temporal.md). Requires
# the pinned toolchain's wasm32-unknown-unknown target:
#   rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
target="$toplevel/target/temporal"
# temporal_rs recurses only a few levels; 128 KiB is ample for its parsers
# and arithmetic, against Rust's 1 MiB default.
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=131072"
"$toplevel/scripts/cargo.sh" build --offline --locked --release --target wasm32-unknown-unknown \
    --manifest-path "$toplevel/crates/temporal/Cargo.toml" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/ferroscript_temporal.wasm" "$toplevel/src/temporal.wasm"
printf 'build-temporal: wrote src/temporal.wasm (%s bytes)\n' "$(stat -c %s "$toplevel/src/temporal.wasm")"
