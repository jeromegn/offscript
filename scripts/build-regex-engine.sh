#!/usr/bin/env bash
# Rebuild src/regex_engine.wasm, the ECMAScript regular expression engine that
# src/regex_engine.rs links into every compiled program (docs/regexp-engine.md).
# Requires the pinned toolchain's wasm32-unknown-unknown target:
#   rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
target="$toplevel/target/regex-engine"
"$toplevel/scripts/cargo.sh" build --offline --release --target wasm32-unknown-unknown \
    --manifest-path "$toplevel/crates/regex-engine/Cargo.toml" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/ferroscript_regex_engine.wasm" "$toplevel/src/regex_engine.wasm"
printf 'build-regex-engine: wrote src/regex_engine.wasm (%s bytes)\n' "$(stat -c %s "$toplevel/src/regex_engine.wasm")"
