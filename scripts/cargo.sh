#!/usr/bin/env bash
set -euo pipefail

# Resolve rust-toolchain.toml at the repository root, even when invoked from
# another workspace or by a parent Cargo with its own toolchain override.
offscript_cargo="$(
    cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." || exit 1
    unset RUSTUP_TOOLCHAIN
    rustup which cargo
)"
# Keep rustc, rustdoc, rustfmt and clippy with Cargo even on Nix.
offscript_toolchain_bin="${offscript_cargo%/*}"
export PATH="$offscript_toolchain_bin:$PATH"
export RUSTC="$offscript_toolchain_bin/rustc"
export RUSTDOC="$offscript_toolchain_bin/rustdoc"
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
exec "$offscript_cargo" "$@"
