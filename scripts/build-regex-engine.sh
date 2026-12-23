#!/usr/bin/env bash
# Rebuild src/regex_engine.wasm, the ECMAScript regular expression engine that
# src/regex_engine.rs links into every compiled program (docs/regexp-engine.md).
# Requires the pinned toolchain's wasm32-unknown-unknown target:
#   rustup target add wasm32-unknown-unknown
#
#   scripts/build-regex-engine.sh           # the checked-in engine
#   scripts/build-regex-engine.sh --names   # the same code with a name section,
#                                           # for profiling; do not commit it
#
# The output does not depend on the checkout's path or the host's Cargo home:
# panic locations embed source paths, whose lengths move the data and so the
# code, so they are remapped (the checkout, Cargo's registry, rust-src), and
# no RUSTC_WRAPPER (which may add remappings of its own) is used. A rebuild
# of an unchanged tree is byte-identical.
set -euo pipefail

names=0
case "${1:-}" in
    --names) names=1 ;;
    "") ;;
    *) echo "usage: $0 [--names]" >&2; exit 2 ;;
esac

toplevel="$(git rev-parse --show-toplevel)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
# Resolve the same rust-toolchain.toml as scripts/cargo.sh.
rustc="$(cd "$toplevel" && unset RUSTUP_TOOLCHAIN && rustup which rustc)"
# rustc maps the standard library's /rustc/<commit> paths to an installed
# rust-src component; map them back.
std_source="$("$rustc" --print sysroot)/lib/rustlib/src/rust=/rustc/$("$rustc" -vV | sed -n 's/^commit-hash: //p')"
target="$toplevel/target/regex-engine"
# The parser and IR passes recurse at most MAX_NESTING_DEPTH (256) levels and
# matching is iterative, so a 256 KiB shadow stack replaces Rust's 1 MiB
# default; the engine memory then starts at 6 pages instead of 18.
# The engine imports its memory (env.memory), so the same module links
# statically into a whole program or loads into a runtime's store on first
# use (docs/lazy-engines.md).
# regress comes from a pinned git fork. Map its Cargo checkout to the path it
# had when vendored, so its panic locations (and the engine) are unchanged.
manifest="$toplevel/crates/regex-engine/Cargo.toml"
"$toplevel/scripts/cargo.sh" fetch --locked --manifest-path "$manifest" >/dev/null
regress_rev="$(sed -n 's|^source = "git+https://github.com/jeromegn/regress.git?rev=[0-9a-f]*#\([0-9a-f]*\)"$|\1|p' "$toplevel/crates/regex-engine/Cargo.lock")"
regress_source="$(ls -d "$cargo_home"/git/checkouts/regress-*/"${regress_rev:0:7}" 2>/dev/null | head -1)"
[ -n "$regress_rev" ] && [ -d "$regress_source" ] || { echo "build-regex-engine: no regress checkout for ${regress_rev:-?}" >&2; exit 1; }
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=262144 -C link-arg=--import-memory --remap-path-prefix=$toplevel=/offscript --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$regress_source=/offscript/vendor/regress --remap-path-prefix=$std_source"
export RUSTC_WRAPPER=""
if [ "$names" = 1 ]; then
    # wasm-ld keeps the name section unless it strips symbols; the code is
    # the same, so function indices in a profile match the stripped build.
    export CARGO_PROFILE_RELEASE_STRIP=debuginfo
    target="$target-names"
fi
"$toplevel/scripts/cargo.sh" build --offline --release --target wasm32-unknown-unknown \
    --manifest-path "$manifest" --target-dir "$target"
cp "$target/wasm32-unknown-unknown/release/offscript_regex_engine.wasm" "$toplevel/src/regex_engine.wasm"
printf 'build-regex-engine: wrote src/regex_engine.wasm (%s bytes%s)\n' "$(stat -c %s "$toplevel/src/regex_engine.wasm")" \
    "$([ "$names" = 1 ] && echo ', with names; rebuild without --names before committing')"
