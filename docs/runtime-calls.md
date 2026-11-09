# Function-call runtime lane

## Session and commits

Start: 8ab4a6b9. Frozen main: 3759cba8. Main comparisons include inherited
work; same-profile start comparisons isolate this session. No merges or pushes.
No Test262 cases were read or executed. Scratch: target/runtime-calls/session4
and target/runtime-loop-work/calls4-*.

| Commit | Change | Isolated instruction saving |
| --- | --- | ---: |
| 1d168561 | Resolve mapping once per compiled prologue | 631–647 per five-formal invocation |
| 399b4079 | Skip empty installation; non-null map helper | 135 with 0 actuals; 23 with 1–4 |
| 79025183 | Guard the first arguments binding slot | 92 per invocation |
| 50ea3644 | Extend grouped instructions from fixed arrays | Removes one explicit temporary Vec per mapped formal |
| Shared ABI | Interpreter uses the same init/map/finish handles | 909–1,011 per interpreted invocation |

Both execution tiers resolve the arguments binding once and pass the existing
mapping object through installation. A null mapping skips installation, and
finish returns immediately for null or already-live mappings. The first-slot
shortcut verifies a local scope, binding key and ArgumentsObject value. Other
layouts, globals and shadowed values retain normal lookup/read behavior.
Duplicate formals still map only their last position; missing actuals stay
unmapped. Finish detaches only the mapping it was given.

The private helper ABI reuses fs_init_mapped_arguments, fs_map_argument and
fs_finish_mapped_arguments, deleting two transitional exports. Environment
analysis retains the mapped-arguments escape marker at initialization. Lazy
cache identity is mapped-arguments-prologue-v5 for the helper signatures.

## Call measurements

Runtime-loop, three-run perf instructions:u medians, CPUs 20–29. Each driver
makes 200k calls, with five formals and the indicated actual count. Every
binary/configuration has its runtime prepared untimed; units are primed too.
Host profiles are compared only with themselves. Sampled helper instruction
shares are estimates, not call counters. Known driver counts give per-call deltas.

| Actuals | Start/final compiled M instructions | Isolated change | Saved/call |
| --- | ---: | ---: | ---: |
| 0 | 541.438 / 366.661 | -32.28% | 874 |
| 1 | 620.633 / 469.648 | -24.33% | 755 |
| 2 | 647.241 / 496.861 | -23.23% | 752 |
| 3 | 674.173 / 524.389 | -22.22% | 749 |
| 4 | 699.981 / 550.804 | -21.31% | 746 |

Compiled counts remain flat after sharing the ABI. Interpreter-only counts
versus the transitional scope-wrapper path: 1.669019 -> 1.466813G at arity 0
(-12.11%); 1.778054 -> 1.596266G at arity 1 (-10.22%); 1.915781 -> 1.733389G
at arity 4 (-9.52%). Final interpreter artifacts: interp-before / interp-finish.

Constructor, class, method and bound-call controls were within 0.03% of start.
Pre-shared-ABI matrix: 254.069720 -> 254.085249G (+0.0061%, flat). Its release
matrix versus frozen main: 265.810771 -> 252.239639G (-5.11%, mostly inherited).
Final shared-ABI release matrix, startup and memory checks are in progress.

## Memory and representation audit

No new allocation, copied arguments, object field, cache or long-lived root is
introduced. Both tiers clear the temporary mapping reference before executing
the body. Snapshots, mapping/slot arrays and their independence are unchanged.
The interpreter initializer's extra local exists only during initialization;
it is not stored in an activation frame. Formal-slot lookups and incoming
JSArgs plus an independent escaping snapshot remain.

The runtime text section stays 8,585,216 bytes. Versus session start, final
portable runtime Wasm is +66 B and serialized image +96 B. The transitional
image was +536 B. Removing wrappers recovers 440 B of image and 272 B of Wasm.
Native helper sizes before final finish change: init 1,505 B / 96-byte stack
reservation, map 297 B / 32 bytes. The old wrappers occupied 40 and 868 B.
Lower allocation traffic does not establish lower RSS.

A shorter split-return wrapper experiment was rejected: identical native text
hash, unchanged frames (112 B at arity 0/1, 128 B at arity 4), and less than
0.11 instruction/call difference. Patch retained only in session scratch.

## Validation and remaining costs

Eighteen encode-checked whole-module default/unoptimized variants pass before
the final ABI consolidation. The final production CLI passes 14 encode-checked
cases across threshold 2 and interpreter-only mode. Coverage includes actual/
formal mismatches, duplicate names, independent activations, mutation, delete,
accessor detachment, strict/default parameters, realms and shadowing with an
existing mapped ArgumentsObject. Final exact Rust corpus checks are pending.
467 library tests passed twice before ABI consolidation; final run is pending.

The agent wrapper forwards filters only after --. An initial command put its
filter before --, inadvertently selecting all ignored tests. Nine unrelated
fixture-dependent audits failed; the requested corpora themselves passed.
The Test262 source audit failed immediately at its unset inventory variable,
before reading cases. Corrected commands use qualified filters with --exact.
No protected runner, adapter, gate, campaign or progress file was changed.

Remaining: formal-slot name lookup, scalar-to-JSArgs storage plus escaping
snapshots, numeric argument boxing, and split-call root spills. A smaller
callee ABI needs measured code-size/dispatch tradeoffs; merely shortening its
wrapper emitted identical machine code. Fixed runtime/startup memory remains
outside this call-path change. The all-axes QuickJS goal is still open.
