#!/usr/bin/env bash
# Cargo for the Intl measurement crates (docs/intl.md): the pinned toolchain,
# offline, one slot of the host-wide build pool when agent slots exist
# (docs/agent-workflow.md), in a memory-limited scope off the perf-gate CPUs.
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
root="${FERROSCRIPT_AGENT_ROOT:-/data/ferro-agents}"
export RUSTC_WRAPPER= CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
if [ -d "$root/slots" ]; then
    waiting=
    while :; do
        for ((slot = 0; slot < ${FERROSCRIPT_AGENT_BUILD_SLOTS:-4}; slot++)); do
            exec {slot_fd}>"$root/slots/build.$slot"
            if flock -n "$slot_fd"; then
                break 2
            fi
            exec {slot_fd}>&-
        done
        [ -n "$waiting" ] || printf 'intl cargo: waiting for a build slot\n' >&2
        waiting=1
        sleep 1
    done
fi
if command -v systemd-run > /dev/null && systemd-run --user --scope --quiet true 2> /dev/null; then
    exec systemd-run --user --scope --quiet \
        --property="MemoryMax=${FERROSCRIPT_AGENT_BUILD_MEMORY_MAX:-4G}" --property=MemorySwapMax=0 \
        taskset -c "${FERROSCRIPT_AGENT_CPUS:-0,1,4-17,20-31}" "$toplevel/scripts/cargo.sh" "$@"
fi
exec "$toplevel/scripts/cargo.sh" "$@"
