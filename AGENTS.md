# Runtime performance and memory

Treat performance and memory behavior as part of implementing runtime features.
Proactively fix clear recurring costs within the changed path before declaring
completion. Optimize ordinary application code while preserving observable
semantics and compatibility.

- **Model the cost first.** Identify execution frequency, ownership, lifetime,
  allocations, copied bytes, lookups, and host/Wasm crossings. Prioritize
  frequency multiplied by avoidable work per operation.
- **Materialize on demand.** Start with compact representations; create maps,
  descriptors, wrappers, and decoded data when needed. Preserve identity,
  aliasing, mutation, reflection, and property ordering through a correct general
  fallback.
- **Reuse stable work.** Precompute immutable metadata and share immutable values
  where useful. Give caches explicit bounds, lifetimes, and invalidation rules.
- **Minimize copies and representations.** Transfer ownership or share immutable
  data when safe; copy when independence requires it. Use bulk operations for
  contiguous data and keep per-element processing in Wasm where practical.
- **Bound retention.** Release completed request bookkeeping and unused roots.
  Bound queues, pools, and buffer capacity; account for slow consumers and small
  views retaining large backing allocations.
- **Count all memory.** Separate fixed runtime/code cost, live data, retained
  capacity, and temporary copies. Lower allocation traffic alone does not prove
  lower resident memory. Check actual layouts and generated code size.
- **Validate proportionally.** State the expected benefit; profile uncertain
  bottlenecks. Check relevant semantics and benchmark equivalent workloads under
  quiet conditions. Shared runtime changes should cover small and large payloads
  and relevant concurrency. Separate compilation from runtime memory; repeat
  noisy results.

Before finishing, inspect the changed path for accidental allocations, copies,
repeated conversions, and unbounded retention. Report measured effects,
correctness checks, and remaining costs; distinguish evidence from expectations.
Recommend broader architectural changes with supporting evidence.

# Parallel agent worktrees

Many agents may build and test on the same host. See the
[worktree guide](docs/agent-workflow.md) for setup and branch checks.

- Build only with `scripts/agent-cargo.sh` and run Test262 only with
  `scripts/agent-test262.sh`. They share host-wide build and test limits.
  For speed, the latter compiles without the optional optimization passes;
  before handing back, rerun your selection once with
  `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`.
  Select test targets (`--test js_regressions`, `--lib`); never build every
  integration test, and do not change `RUSTC_WRAPPER` or `CARGO_TARGET_DIR`.
- Never use `git stash`. Every worktree shares one stash with the user's own
  checkout, so a pop or drop can take someone else's work. Keep work in
  progress as commits on your own branch.
- Add regressions as `tests/js/NAME.js` (with an optional exact `NAME.stdout`),
  not as new `tests/*.rs` files.
- Do not edit `tests/test262-campaign.json`, `tests/test262-progress.json` or
  `docs/test262-progress.{json,svg}`. Record measurements with
  `scripts/test262-progress.py record`, which writes a new file, and describe the
  feature in its own `docs/` file. Do not change the Test262 runner, adapter
  (`src/conformance.rs`), gates or agent scripts either. Run
  `scripts/agents.py check --path .` before handing a branch back. It compares
  with local `main` by default. For work based on another branch or commit,
  pass that revision with `--base`.
- The merge queue rejects a change if a passing Test262 variant stops passing
  or if `scripts/perf-gate.py` finds a Zoo score more than 5% lower, a compile
  more than 15% slower, or output more than 2% larger. Prefer guarded fast paths
  with a correct general fallback over slowing ordinary operations, and do not
  wrap hot code in try regions or scope-capturing helpers it does not need.
