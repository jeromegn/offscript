#!/usr/bin/env bash
# Rebuild src/normalizer.wasm, the Unicode normalizer that src/regex_engine.rs
# links into compiled programs that can reach String.prototype.normalize or
# localeCompare (docs/string-normalize.md). Requires the pinned toolchain's
# wasm32-unknown-unknown target:
#   rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
target="$toplevel/target/normalizer"
# Normalization is iterative and its working state is a few hundred bytes, so
# a 64 KiB shadow stack replaces Rust's 1 MiB default.
# The engine imports its memory (env.memory), so the same module links
# statically into a whole program or loads into a runtime's store on first
# use (docs/lazy-engines.md).
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=65536 -C link-arg=--import-memory"
"$toplevel/scripts/cargo.sh" build --offline --release --target wasm32-unknown-unknown \
    --manifest-path "$toplevel/crates/normalizer/Cargo.toml" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/ferroscript_normalizer.wasm" "$toplevel/src/normalizer.wasm"
printf 'build-normalizer: wrote src/normalizer.wasm (%s bytes)\n' "$(stat -c %s "$toplevel/src/normalizer.wasm")"
