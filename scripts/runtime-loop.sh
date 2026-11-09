#!/usr/bin/env bash
# Shared build slots, parallel fixed-work guest profiles, no timed Zoo harness.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/runtime-loop-work/tmp
export TMPDIR="$PWD/target/runtime-loop-work/tmp"
exec 9>target/runtime-loop-work/loop.lock
flock 9
# agent-cargo's build command pins --profile test262. Its rustc passthrough
# accepts custom profiles; retain the same shared slot pool and memory/CPU
# limits around that passthrough. Do not modify the shared agent wrapper.
profile=runtime-loop
if [[ " ${*} " == *" --release "* ]]; then profile=release; fi
build_target=(--bin ferroscript)
if [[ " ${*} " == *" --prepare-probe "* ]]; then build_target=(--example tier0_prepare); fi
if [[ " ${*} " == *" --count-probe "* ]]; then build_target=(--example runtime_helper_counts); fi
source_fingerprint() {
    # Include untracked sources too. Refuse an ambiguous baseline when an edit
    # arrives while waiting for a build slot or while rustc reads the sources.
    {
        rg --files src crates vendor/jawsm vendor/tarnik vendor/tarnik-ast examples \
            -0 | sort -z | xargs -0 sha256sum
        sha256sum Cargo.toml Cargo.lock build.rs
    } | sha256sum
}
if [[ " ${*} " != *" --skip-build "* ]]; then
    source_before=$(source_fingerprint)
    root="${FERROSCRIPT_AGENT_ROOT:-/data/ferro-agents}"
    acquired=
    until [[ -n "$acquired" ]]; do
        for ((slot=0; slot<${FERROSCRIPT_AGENT_BUILD_SLOTS:-4}; slot++)); do
            exec {build_fd}>"$root/slots/${FERROSCRIPT_AGENT_SLOT_POOL:-}build.$slot"
            if flock -n "$build_fd"; then acquired=1; break; fi
            exec {build_fd}>&-
        done
        if [[ -z "$acquired" ]]; then
            # Queue on a slot instead of repeatedly losing races to other
            # polling builders on this shared host. Spread waiters by PID.
            slot=$((BASHPID % ${FERROSCRIPT_AGENT_BUILD_SLOTS:-4}))
            exec {build_fd}>"$root/slots/${FERROSCRIPT_AGENT_SLOT_POOL:-}build.$slot"
            flock "$build_fd"
            acquired=1
        fi
    done
    CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" systemd-run --user --scope --quiet \
        --property="MemoryMax=${FERROSCRIPT_AGENT_BUILD_MEMORY_MAX:-4G}" --property=MemorySwapMax=0 \
        taskset -c "${FERROSCRIPT_AGENT_CPUS:-0,1,4-17,20-31}" \
        scripts/agent-cargo.sh rustc --locked --offline --profile "$profile" \
        --features test262-cache "${build_target[@]}" \
        > "target/runtime-loop-work/build-$profile.log" 2>&1
    exec {build_fd}>&-
    if [[ "$source_before" != "$(source_fingerprint)" ]]; then
        echo "runtime-loop: sources changed during the build; rerun before measuring" >&2
        exit 1
    fi
fi
if [[ " ${*} " == *" --build-only "* ]]; then exit 0; fi
exec python3 scripts/runtime-loop.py "$@"
