#!/usr/bin/env bash
# Required selected-target checks, sequential foreground processes. Agent
# wrapper supplies the host slots and memory-capped scopes. No Test262 runner.
set -u
out=${1:-target/startup-faults-round2/checks-final}
# Each invocation gets a fresh status receipt.
mkdir -p "$out"
: > "$out/status.tsv"
run_check() {
  local name=$1 bound=$2
  shift 2
  timeout --kill-after=30s "$bound" "$@" > "$out/$name.log" 2>&1
  local result=$?
  printf '%s\t%s\n' "$name" "$result" >> "$out/status.tsv"
  printf '%s finished: %s\n' "$name" "$result"
}
run_check js_regressions 3000s scripts/agent-cargo.sh test --test js_regressions
run_check lib 3000s scripts/agent-cargo.sh test --lib
run_check cli 3000s scripts/agent-cargo.sh test --test cli
run_check corpus-2 3000s env FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_CHECK_ENCODE=1 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture
run_check corpus-inf 3000s env FERROSCRIPT_TIER_THRESHOLD=inf FERROSCRIPT_CHECK_ENCODE=1 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture
run_check agents 120s python3 scripts/agents.py check --path .
