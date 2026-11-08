#!/usr/bin/env bash
# Exact-source producer + final embedded CLI. All builds use the agent wrapper.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/embedded-bootstrap/tmp
export TMPDIR="$PWD/target/embedded-bootstrap/tmp"
features=()
if [[ -n ${FERROSCRIPT_BUILD_FEATURES:-} ]]; then
    features=(--features "$FERROSCRIPT_BUILD_FEATURES")
fi
scripts/agent-cargo.sh build --bin ferroscript "${features[@]}"
cp target/test262/ferroscript target/embedded-bootstrap/ferroscript
export FERROSCRIPT_PRECOMPILE_BIN="$PWD/target/embedded-bootstrap/ferroscript"
export FERROSCRIPT_PRECOMPILE_CONFIGS="${FERROSCRIPT_PRECOMPILE_CONFIGS:-cli,bowser}"
scripts/agent-cargo.sh build --bin ferroscript "${features[@]}" --features embed-precompiled-runtimes
