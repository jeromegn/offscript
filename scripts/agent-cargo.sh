#!/usr/bin/env bash
# Cargo for parallel agent worktrees. Every worktree builds the one shared
# configuration (test262 profile, test262-cache feature) incrementally in its
# own target directory, normally a reflinked clone of the golden target made by
# scripts/agents.py. A host-wide pool of build slots bounds concurrent builds,
# and each build runs in its own memory-limited scope. `test` builds the test
# binaries under a build slot, then runs them under a test slot, each binary in
# a scope with the test memory limit. See docs/agent-workflow.md.
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
command="${1:?usage: agent-cargo.sh <build|check|clippy|run|test> [cargo args...]}"
shift
case "$command" in
    build|check|clippy|run|test) ;;
    *) exec "$script_dir/cargo.sh" "$command" "$@" ;;
esac

# Each tests/*.rs file is a separate binary of about 70 MB that links all of
# Ferroscript; after a runtime edit, building every one of them takes minutes.
if [ "$command" = test ] && [ -z "${FERROSCRIPT_AGENT_ALL_TESTS:-}" ]; then
    selected=
    for argument in "$@"; do
        case "$argument" in
            --) break ;;
            --test|--test=*|--lib|--bin|--bin=*|--doc|--example|--example=*) selected=1 ;;
        esac
    done
    if [ -z "$selected" ]; then
        printf '%s\n' 'agent-cargo: select test targets, e.g. --test js_regressions or --lib;' \
            'set FERROSCRIPT_AGENT_ALL_TESTS=1 to build every integration test binary.' >&2
        exit 2
    fi
fi

toplevel="$(git rev-parse --show-toplevel)"
root="${FERROSCRIPT_AGENT_ROOT:-/data/ferro-agents}"
mkdir -p "$root/slots"

# Hold one slot of a host-wide pool on descriptor slot_fd. The descriptor stays
# open across exec and in children, which hold the slot until they exit.
# FERROSCRIPT_AGENT_SLOT_POOL names a separate set of pools; the merge queue
# uses its own so its gates never wait behind agent runs.
acquire_slot() {
    local pool=$1 count=$2 waiting= slot
    while :; do
        for ((slot = 0; slot < count; slot++)); do
            exec {slot_fd}>"$root/slots/${FERROSCRIPT_AGENT_SLOT_POOL:-}$pool.$slot"
            if flock -n "$slot_fd"; then
                return
            fi
            exec {slot_fd}>&-
        done
        if [ -z "$waiting" ]; then
            printf 'agent-cargo: waiting for one of %s %s slots\n' "$count" "$pool" >&2
            waiting=1
        fi
        sleep 1
    done
}

# A wrapper that adds compiler arguments, such as kache, defeats incremental
# reuse; switching it on or off also discards the incremental state.
export RUSTC_WRAPPER= NIX_HARDENING_ENABLE= CARGO_INCREMENTAL=1
export CARGO_TARGET_DIR="$toplevel/target"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
# Agent work stays off the cores scripts/perf-gate.py measures on (2, 3 and
# their SMT siblings 18, 19 on this host).
cpus="${FERROSCRIPT_AGENT_CPUS:-0,1,4-17,20-31}"
cargo=(systemd-run --user --scope --quiet
    --property="MemoryMax=${FERROSCRIPT_AGENT_BUILD_MEMORY_MAX:-4G}" --property=MemorySwapMax=0
    taskset -c "$cpus" "$script_dir/cargo.sh" "$command" --locked --offline --profile test262
    --features test262-cache)

cargo_args=()
test_args=()
separated=
for argument in "$@"; do
    if [ -z "$separated" ] && [ "$argument" = -- ]; then
        separated=1
    elif [ -n "$separated" ]; then
        test_args+=("$argument")
    else
        cargo_args+=("$argument")
    fi
done
run_tests=
if [ "$command" = test ]; then
    run_tests=1
    for argument in "${cargo_args[@]}"; do
        case "$argument" in --no-run|--doc) run_tests= ;; esac
    done
fi
acquire_slot build "${FERROSCRIPT_AGENT_BUILD_SLOTS:-4}"
if [ -z "$run_tests" ]; then
    exec "${cargo[@]}" "$@"
fi

artifacts="$(mktemp)"
trap 'rm -f "$artifacts"' EXIT
"${cargo[@]}" --no-run --message-format=json-render-diagnostics "${cargo_args[@]}" > "$artifacts"
exec {slot_fd}>&-
mapfile -t executables < <(python3 -I -c '
import json, sys
for line in open(sys.argv[1]):
    try:
        message = json.loads(line)
    except ValueError:
        continue
    if message.get("reason") == "compiler-artifact" and message.get("executable") \
            and message.get("profile", {}).get("test"):
        print(message["executable"])
' "$artifacts")

# Tests of one binary run in parallel threads, and each compiles a complete
# module with Wasmtime; the thread default bounds that memory. Test binaries
# use their own pool so they do not wait behind long Test262 runs.
acquire_slot unit "${FERROSCRIPT_AGENT_UNIT_SLOTS:-3}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-4}"
# Test threads run guest code; give them room above the 2 MiB guest stack
# (docs/stack-overflow.md).
export RUST_MIN_STACK="${RUST_MIN_STACK:-8388608}"
failed=0
for executable in "${executables[@]}"; do
    printf '     Running %s\n' "${executable#"$toplevel"/}" >&2
    (cd "$toplevel" && systemd-run --user --scope --quiet \
        --property="MemoryMax=${FERROSCRIPT_AGENT_TEST_MEMORY_MAX:-8G}" --property=MemorySwapMax=0 \
        taskset -c "$cpus" "$executable" "${test_args[@]}") || failed=1
done
exit "$failed"
