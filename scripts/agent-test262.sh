#!/usr/bin/env bash
# Run selected Test262 files with this worktree's agent-cargo.sh binary, tuned
# for iteration speed: 32-case batches, a host-wide verified inventory and
# Wasmtime function cache reused across runs, and compilation without the
# optional optimization passes (FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 restores the
# shipping configuration). A host-wide pool of test slots bounds concurrent
# runs. Later arguments override the defaults, e.g. --batch-size 1.
#
#   scripts/agent-test262.sh --path built-ins/Iterator/prototype/toArray
#   scripts/agent-test262.sh --failing-from target/test262-agent/RUN   # rerun only its failures
#   scripts/agent-test262.sh --paths-from FILE   # one test path or directory per line
set -euo pipefail

# --failing-from REPORT selects the files with a non-passing variant in an
# earlier report, so iteration reruns failures rather than whole directories.
arguments=()
while [ "$#" -gt 0 ]; do
    if [ "$1" = --failing-from ]; then
        mapfile -t failing < <(python3 -I -c '
import json, sys
seen = set()
for line in open(sys.argv[1] + "/results.jsonl"):
    row = json.loads(line)
    if row["status"] != "pass" and row["path"] not in seen:
        seen.add(row["path"])
        print(row["path"])
' "$2")
        if [ "${#failing[@]}" -eq 0 ]; then
            printf 'agent-test262: no failing variants in %s\n' "$2" >&2
            exit 0
        fi
        for path in "${failing[@]}"; do
            arguments+=(--path "$path")
        done
        shift 2
    elif [ "$1" = --paths-from ]; then
        while IFS= read -r path; do
            [ -n "$path" ] && arguments+=(--path "$path")
        done < "$2"
        shift 2
    else
        arguments+=("$1")
        shift
    fi
done
set -- "${arguments[@]}"

toplevel="$(git rev-parse --show-toplevel)"
binary="$toplevel/target/test262/ferroscript"
if [ ! -x "$binary" ]; then
    printf 'agent-test262: %s is missing; run scripts/agent-cargo.sh build --bin ferroscript\n' "$binary" >&2
    exit 2
fi
root="${FERROSCRIPT_AGENT_ROOT:-/data/ferro-agents}"
slots="${FERROSCRIPT_AGENT_TEST_SLOTS:-4}"
mkdir -p "$root/slots"
waiting=
while :; do
    for ((slot = 0; slot < slots; slot++)); do
        exec {slot_fd}>"$root/slots/${FERROSCRIPT_AGENT_SLOT_POOL:-}test.$slot"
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
