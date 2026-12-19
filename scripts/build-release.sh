#!/usr/bin/env bash
# Build a single-file production `offscript` CLI with embedded precompiled
# runtimes, in two stages:
#
#   1. A bootstrap CLI from these exact sources (target/release-bootstrap/).
#   2. The final CLI, whose build.rs runs the bootstrap's `precompile` command
#      and embeds the resulting native runtime artifacts (target/release/).
#
# The result is target/release/offscript. Usage: scripts/build-release.sh
#
# Environment knobs:
#   OFFSCRIPT_RELEASE_FEATURES    Cargo features for both stages (default: http).
#   OFFSCRIPT_PRECOMPILE_CONFIGS  Comma-separated runtime configs to embed:
#                                 default, cli, http, browser (default: cli,http).
#   OFFSCRIPT_PRECOMPILE_TARGET   CPU baseline for embedded native code:
#                                 baseline (x86-64-v2 on x86_64, base AArch64 on
#                                 aarch64), x86-64-v2, x86-64-v3, or native
#                                 (this machine only; default: baseline).
#   OFFSCRIPT_PRECOMPILE_RUNTIMES Comma-separated runtime targets to embed
#                                 (default: script,script+host_fetch+node_compat).
#   OFFSCRIPT_ELF_RELR=0          Linux x86_64 only: do not pack relative
#                                 relocations (DT_RELR). Required for binaries
#                                 that must load on glibc older than 2.36.
#   OFFSCRIPT_BUILD_REVISION      Git revision shown in --version. Defaults to
#                                 HEAD when building from a Git checkout.
#   CARGO                         Cargo command override.
#
# Uses scripts/cargo.sh (the pinned 1.99.0 toolchain) when rustup provides it,
# otherwise `cargo` from PATH (rust-toolchain.toml still selects 1.99.0).
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
root="$PWD"

if [[ -z ${OFFSCRIPT_BUILD_REVISION:-} ]] && [[ -e "$root/.git" ]]; then
    if revision=$(git rev-parse --verify HEAD 2>/dev/null); then
        export OFFSCRIPT_BUILD_REVISION="$revision"
    fi
fi

if [[ -n ${CARGO:-} ]]; then
    cargo=("$CARGO")
elif command -v rustup >/dev/null 2>&1 && rustup which --toolchain 1.99.0 cargo >/dev/null 2>&1; then
    cargo=("$root/scripts/cargo.sh")
else
    cargo=(cargo)
fi

features="${OFFSCRIPT_RELEASE_FEATURES:-http}"
bootstrap_dir="$root/target/release-bootstrap"
mkdir -p "$bootstrap_dir/tmp"
# The precompiler writes temporaries; keep them on the build volume.
export TMPDIR="$bootstrap_dir/tmp"

echo "==> Stage 1: bootstrap CLI (features: $features)" >&2
"${cargo[@]}" build --locked --release --features "$features" --bin offscript
bootstrap="$bootstrap_dir/offscript"
cp -f "$root/target/release/offscript" "$bootstrap.new"
mv -f "$bootstrap.new" "$bootstrap"
chmod 0755 "$bootstrap"

export OFFSCRIPT_PRECOMPILE_BIN="$bootstrap"
export OFFSCRIPT_PRECOMPILE_CONFIGS="${OFFSCRIPT_PRECOMPILE_CONFIGS:-cli,http}"
export OFFSCRIPT_PRECOMPILE_TARGET="${OFFSCRIPT_PRECOMPILE_TARGET:-baseline}"
export OFFSCRIPT_PRECOMPILE_RUNTIMES="${OFFSCRIPT_PRECOMPILE_RUNTIMES:-script,script+host_fetch+node_compat}"

echo "==> Stage 2: embedded CLI (configs: $OFFSCRIPT_PRECOMPILE_CONFIGS, runtimes: $OFFSCRIPT_PRECOMPILE_RUNTIMES, target: $OFFSCRIPT_PRECOMPILE_TARGET)" >&2
"${cargo[@]}" build --locked --release --features "$features,embed-precompiled-runtimes" --bin offscript

echo "==> Built $root/target/release/offscript" >&2
"$root/target/release/offscript" --version
