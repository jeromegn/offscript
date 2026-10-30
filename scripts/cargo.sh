#!/usr/bin/env bash
set -euo pipefail

# Nix can put its rustc ahead of rustup even when running `rustup run ... cargo`.
# Keep cargo, rustc, rustdoc, rustfmt and clippy on the pinned toolchain together.
ferroscript_toolchain_bin="$(dirname "$(rustup which --toolchain 1.99.0 cargo)")"
export PATH="$ferroscript_toolchain_bin:$PATH"
export RUSTC="$ferroscript_toolchain_bin/rustc"
export RUSTDOC="$ferroscript_toolchain_bin/rustdoc"
# tikv-jemalloc-sys builds jemalloc with make; on hosts without it on PATH,
# use a GNU make from the Nix store.
if ! command -v make >/dev/null; then
    for make in /nix/store/*-gnumake-*/bin/make; do
        if [ -x "$make" ]; then
            export PATH="$PATH:$(dirname "$make")"
            break
        fi
    done
fi
exec "$ferroscript_toolchain_bin/cargo" "$@"
