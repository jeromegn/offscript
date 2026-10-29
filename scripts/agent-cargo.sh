#!/usr/bin/env bash
# Cargo for parallel agent worktrees. Every worktree builds the one shared
# configuration (test262 profile, test262-cache feature) incrementally in its
# own target directory, normally a reflinked clone of the golden target made by
# scripts/agents.py. A host-wide pool of build slots bounds concurrent builds,
# and each build runs in its own memory-limited scope. See docs/agent-workflow.md.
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
slots="${FERROSCRIPT_AGENT_BUILD_SLOTS:-4}"
mkdir -p "$root/slots"
waiting=
while :; do
    for ((slot = 0; slot < slots; slot++)); do
        # The descriptor stays open across exec, so the whole build holds the slot.
        exec {slot_fd}>"$root/slots/build.$slot"
        if flock -n "$slot_fd"; then
            break 2
        fi
        exec {slot_fd}>&-
    done
    if [ -z "$waiting" ]; then
        printf 'agent-cargo: waiting for one of %s build slots\n' "$slots" >&2
        waiting=1
    fi
    sleep 1
done

# A wrapper that adds compiler arguments, such as kache, defeats incremental
# reuse; switching it on or off also discards the incremental state.
export RUSTC_WRAPPER= NIX_HARDENING_ENABLE= CARGO_INCREMENTAL=1
export CARGO_TARGET_DIR="$toplevel/target"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
exec systemd-run --user --scope --quiet \
    --property="MemoryMax=${FERROSCRIPT_AGENT_BUILD_MEMORY_MAX:-4G}" \
    --property=MemorySwapMax=0 \
    "$script_dir/cargo.sh" "$command" --locked --offline --profile test262 \
    --features test262-cache "$@"
