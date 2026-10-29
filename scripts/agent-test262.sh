#!/usr/bin/env bash
# Run selected Test262 files with this worktree's agent-cargo.sh binary, tuned
# for iteration speed: 32-case batches, a host-wide verified inventory and
# Wasmtime function cache reused across runs, and compilation without the
# optional optimization passes (FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 restores the
# shipping configuration). A host-wide pool of test slots bounds concurrent
# runs. Later arguments override the defaults, e.g. --batch-size 1.
#
#   scripts/agent-test262.sh --path built-ins/Iterator/prototype/toArray
set -euo pipefail

toplevel="$(git rev-parse --show-toplevel)"
binary="$toplevel/target/test262/ferroscript"
if [ ! -x "$binary" ]; then
    printf 'agent-test262: %s is missing; run scripts/agent-cargo.sh build --bin ferroscript\n' "$binary" >&2
    exit 2
fi
root="${FERROSCRIPT_AGENT_ROOT:-/data/ferro-agents}"
slots="${FERROSCRIPT_AGENT_TEST_SLOTS:-3}"
mkdir -p "$root/slots"
waiting=
while :; do
    for ((slot = 0; slot < slots; slot++)); do
        exec {slot_fd}>"$root/slots/test.$slot"
        if flock -n "$slot_fd"; then
            break 2
        fi
        exec {slot_fd}>&-
    done
    if [ -z "$waiting" ]; then
        printf 'agent-test262: waiting for one of %s test slots\n' "$slots" >&2
        waiting=1
    fi
    sleep 1
done

output="$toplevel/target/test262-agent/$(date -u +%Y%m%dT%H%M%S.%NZ)"
printf 'agent-test262: report directory %s\n' "$output" >&2
compiler=(--unoptimized)
if [ -n "${FERROSCRIPT_AGENT_TEST_OPTIMIZED:-}" ]; then
    compiler=()
fi
# A scope that reaches its memory limit kills test processes, which would be
# misreported as crashes; the limit only protects the host from runaway cases.
exec systemd-run --user --scope --quiet \
    --property="MemoryMax=${FERROSCRIPT_AGENT_TEST_MEMORY_MAX:-8G}" \
    --property=MemorySwapMax=0 \
    taskset -c "${FERROSCRIPT_AGENT_CPUS:-0,1,4-17,20-31}" \
    python3 "$toplevel/scripts/test262.py" --ferro "$binary" --output "$output" \
    --sample-per-group 0 --jobs "${FERROSCRIPT_AGENT_TEST_JOBS:-4}" --timeout 90 \
    --batch-size 32 --inventory-cache "$root/test262-inventory" \
    --wasmtime-cache-dir "$root/wasmtime-cache" "${compiler[@]}" "$@"
