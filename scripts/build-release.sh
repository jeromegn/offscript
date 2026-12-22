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
# On x86-64 and ARM64 Linux, install the matching Rust musl target and
# musl-tools first. See docs/releasing.md for the build prerequisites.
#
# Environment knobs:
#   OFFSCRIPT_RELEASE_TARGET      Defaults to static musl on x86-64 and ARM64
#                                 Linux, otherwise the Rust host. Set to host
#                                 to build for the local Rust host explicitly.
#   OFFSCRIPT_RELEASE_FEATURES    Cargo features for both stages (default: http).
#   OFFSCRIPT_PRECOMPILE_CONFIGS  Comma-separated runtime configs to embed:
#                                 default, cli, http, browser (default: cli,http).
#   OFFSCRIPT_PRECOMPILE_TARGET   CPU baseline for embedded native code:
#                                 baseline (x86-64-v2 on x86_64, base AArch64 on
#                                 aarch64), x86-64-v2, x86-64-v3, or native
#                                 (this machine only; default: baseline).
#   OFFSCRIPT_PRECOMPILE_RUNTIMES Comma-separated runtime targets to embed
#                                 (default: script,script+host_fetch+node_compat).
#   OFFSCRIPT_ELF_RELR=0          GNU/Linux x86_64 only: skip packing
#                                 relative relocations (DT_RELR) for binaries
#                                 that must load on glibc older than 2.36.
#   OFFSCRIPT_BUILD_REVISION      Git revision shown in --version. Defaults to
#                                 HEAD when building from a Git checkout.
#   CARGO                         Cargo command override.
#
# Use rust-toolchain.toml for both stages when rustup is available.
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
elif command -v rustup >/dev/null 2>&1 && rustc=$(rustup which rustc 2>/dev/null); then
    # Keep the target probe, Cargo and rustc together even on Nix hosts with
    # a different compiler on PATH. The bundled jemalloc build needs make.
    export PATH="$(dirname "$rustc"):$PATH"
    export RUSTC="$rustc" RUSTDOC="$(rustup which rustdoc)"
    if ! command -v make >/dev/null; then
        for make in /nix/store/*-gnumake-*/bin/make; do
            if [[ -x "$make" ]]; then
                export PATH="$PATH:$(dirname "$make")"
                break
            fi
        done
    fi
    cargo=("$(rustup which cargo)")
else
    cargo=(cargo)
fi

features="${OFFSCRIPT_RELEASE_FEATURES:-http}"
bootstrap_dir="$root/target/release-bootstrap"
mkdir -p "$bootstrap_dir/tmp"
# The precompiler writes temporaries; keep them on the build volume.
export TMPDIR="$bootstrap_dir/tmp"

# Both stages must run here and target exactly the same Rust triple. In
# particular, a GNU bootstrap produces incompatible embedded cache keys.
host=$("${rustc:-rustc}" -vV | sed -n 's/^host: //p')
case "$host" in
    x86_64-unknown-linux-*|aarch64-unknown-linux-*) default="${host%%-*}-unknown-linux-musl" ;;
    *) default="$host" ;;
esac
target="${OFFSCRIPT_RELEASE_TARGET:-$default}"
if [[ "$target" == host ]]; then target="$host"; fi
if [[ -z "$host" || ( "$target" != "$host" && "$target" != "$default" ) ]]; then
    echo "Cannot run the $target bootstrap on $host. Use a matching native runner." >&2
    exit 1
fi

build=(build --locked --release --bin offscript)
output="$root/target/release/offscript"
binary="$output"
if [[ "$target" != "$host" ]]; then
    build+=(--target "$target")
    binary="$root/target/$target/release/offscript"
    # Rust supplies its own static musl startup files and C runtime. Use
    # musl headers for target C dependencies, leaving build tools native.
    suffix=${target//-/_}
    cc_var=CC_$suffix
    if [[ -z ${!cc_var:-} ]]; then
        command -v musl-gcc >/dev/null || {
            echo 'Install musl-tools or set OFFSCRIPT_RELEASE_TARGET=host for a native build.' >&2
            exit 1
        }
        export "$cc_var=musl-gcc"
        flags_var=CFLAGS_$suffix
        # Ubuntu's AArch64 libgcc dispatches outlined atomics via glibc's
        # __getauxval. Emit baseline ARMv8 instructions for musl instead.
        if [[ "$target" == aarch64-unknown-linux-musl ]]; then
            export "$flags_var=${!flags_var:-} -mno-outline-atomics"
        fi
        # Debian/Ubuntu musl-gcc omits <linux/random.h> used by AWS-LC.
        # Expose only kernel headers, keeping glibc headers out of the search.
        if ! echo '#include <linux/random.h>' | musl-gcc -E -x c - >/dev/null 2>&1; then
            headers="$bootstrap_dir/kernel-headers"
            mkdir -p "$headers"
            ln -sfn /usr/include/linux /usr/include/asm-generic "/usr/include/$(gcc -print-multiarch)/asm" "$headers/"
            export "$flags_var=${!flags_var:-} -isystem$headers"
        fi
    fi
fi

echo "==> Stage 1: bootstrap CLI ($target, features: $features)" >&2
"${cargo[@]}" "${build[@]}" --features "$features"
bootstrap="$bootstrap_dir/offscript"
cp -f "$binary" "$bootstrap.new"
mv -f "$bootstrap.new" "$bootstrap"
chmod 0755 "$bootstrap"

export OFFSCRIPT_PRECOMPILE_BIN="$bootstrap"
export OFFSCRIPT_PRECOMPILE_CONFIGS="${OFFSCRIPT_PRECOMPILE_CONFIGS:-cli,http}"
export OFFSCRIPT_PRECOMPILE_TARGET="${OFFSCRIPT_PRECOMPILE_TARGET:-baseline}"
export OFFSCRIPT_PRECOMPILE_RUNTIMES="${OFFSCRIPT_PRECOMPILE_RUNTIMES:-script,script+host_fetch+node_compat}"

echo "==> Stage 2: embedded CLI (configs: $OFFSCRIPT_PRECOMPILE_CONFIGS, runtimes: $OFFSCRIPT_PRECOMPILE_RUNTIMES, target: $OFFSCRIPT_PRECOMPILE_TARGET)" >&2
"${cargo[@]}" "${build[@]}" --features "$features,embed-precompiled-runtimes"

"$binary" --version
if [[ "$binary" != "$output" ]]; then
    # Keep the public path stable without writing through Cargo's hard links.
    mkdir -p "$(dirname "$output")"
    install -m 0755 "$binary" "$output.new"
    mv -f "$output.new" "$output"
fi
echo "==> Built $output" >&2
