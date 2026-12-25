#!/usr/bin/env bash
# Exact-source producer + final embedded CLI. All builds use the agent wrapper.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/embedded-bootstrap/tmp
export TMPDIR="$PWD/target/embedded-bootstrap/tmp"
features=()
if [[ -n ${OFFSCRIPT_BUILD_FEATURES:-} ]]; then
    features=(--features "$OFFSCRIPT_BUILD_FEATURES")
fi
scripts/agent-cargo.sh build --bin offscript --features probe-package-layout "${features[@]}"
cp target/test262/offscript target/embedded-bootstrap/offscript
export OFFSCRIPT_PRECOMPILE_BIN="$PWD/target/embedded-bootstrap/offscript"
export OFFSCRIPT_PRECOMPILE_CONFIGS="${OFFSCRIPT_PRECOMPILE_CONFIGS:-cli,browser}"
scripts/agent-cargo.sh build --bin offscript "${features[@]}" --features embed-precompiled-runtimes
