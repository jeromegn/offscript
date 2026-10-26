#!/usr/bin/env bash
set -euo pipefail

# Build the upstream release locally; no system installation or Cargo dependency.
project_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
quickjs_version=2026-06-04
quickjs_root="$project_root/target/tools/quickjs"
quickjs_archive="$quickjs_root/quickjs-$quickjs_version.tar.xz"
mkdir -p "$quickjs_root"
if [[ ! -f "$quickjs_archive" ]]; then
    curl -fL "https://bellard.org/quickjs/quickjs-$quickjs_version.tar.xz" -o "$quickjs_archive"
fi
printf '%s  %s\n' b376e839b322978313d929fd20663b11ba58b75df5a46c126dd19ea2fa70ad2a "$quickjs_archive" |
    sha256sum --check --status
if [[ ! -d "$quickjs_root/quickjs-$quickjs_version" ]]; then
    tar -xJf "$quickjs_archive" -C "$quickjs_root"
fi
make -C "$quickjs_root/quickjs-$quickjs_version" -j4 CONFIG_LTO=y qjs
printf '\nQuickJS executable: %s\n' "$quickjs_root/quickjs-$quickjs_version/qjs"
