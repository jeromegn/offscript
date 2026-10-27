#!/usr/bin/env bash
# Run a Cargo invocation in a bounded Linux user scope. This protects the host
# even if one rustc process grows far beyond the expected per-job footprint.
set -euo pipefail

ferroscript_script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"

if ! command -v systemd-run >/dev/null 2>&1; then
    printf '%s\n' 'systemd-run is required for the Cargo memory guard.' >&2
    exit 1
fi

exec systemd-run --user --scope --quiet \
    --property="MemoryMax=${FERROSCRIPT_CARGO_MEMORY_MAX:-8G}" \
    --property="MemorySwapMax=${FERROSCRIPT_CARGO_SWAP_MAX:-0}" \
    "$ferroscript_script_dir/cargo.sh" "$@"
