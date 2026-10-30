#!/usr/bin/env bash
# Rebuild src/regex_engine.wasm, the ECMAScript regular expression engine that
# src/regex_engine.rs links into every compiled program (docs/regexp-engine.md).
# Requires the pinned toolchain's wasm32-unknown-unknown target:
#   rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
target="$toplevel/target/regex-engine"
# The parser and IR passes recurse at most MAX_NESTING_DEPTH (256) levels and
# matching is iterative, so a 256 KiB shadow stack replaces Rust's 1 MiB
# default; the engine memory then starts at 6 pages instead of 18.
# The engine imports its memory (env.memory), so the same module links
# statically into a whole program or loads into a runtime's store on first
# use (docs/lazy-engines.md).
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=262144 -C link-arg=--import-memory"
"$toplevel/scripts/cargo.sh" build --offline --release --target wasm32-unknown-unknown \
    --manifest-path "$toplevel/crates/regex-engine/Cargo.toml" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/ferroscript_regex_engine.wasm" "$toplevel/src/regex_engine.wasm"
printf 'build-regex-engine: wrote src/regex_engine.wasm (%s bytes)\n' "$(stat -c %s "$toplevel/src/regex_engine.wasm")"
