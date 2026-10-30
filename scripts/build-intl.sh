#!/usr/bin/env bash
# Rebuild src/intl.wasm, the ECMA-402 engine that src/regex_engine.rs links
# into compiled programs that can reach Intl (docs/intl.md). Requires the
# pinned toolchain's wasm32-unknown-unknown target:
#   rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
target="$toplevel/target/intl-engine"
# ICU4X's formatters and segmenters recurse little; 64 KiB of shadow stack
# replaces Rust's 1 MiB default, as for the normalizer.
# The engine imports its memory (env.memory), so the same module links
# statically into a whole program or loads into a runtime's store on first
# use (docs/lazy-engines.md). It also exports that memory under the name the
# ferroscript:intl host functions read from their caller.
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=65536 -C link-arg=--import-memory -C link-arg=--export-memory=ferroscript.intl.memory"
"$toplevel/scripts/cargo.sh" build --offline --locked --release --target wasm32-unknown-unknown \
    --manifest-path "$toplevel/crates/intl/Cargo.toml" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/ferroscript_intl.wasm" "$toplevel/src/intl.wasm"
printf 'build-intl: wrote src/intl.wasm (%s bytes)\n' "$(stat -c %s "$toplevel/src/intl.wasm")"
