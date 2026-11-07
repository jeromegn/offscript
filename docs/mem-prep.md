# Preparation memory: compact capture tables

Branch `agent/mem-prep`, starting at `558bcebc`. Scratch receipts are under
`target/mem-prep-session14/`. No runtime/unit format, cache identity, pool
policy or generated Wasm changes.

## Cost and implementation

Capture records are written per cross-closure reference, sorted/deduplicated,
expanded through enclosing functions, then copied into the final catalog.
The two optional indexes previously used eight bytes each. Store the existing
non-max semantic index types as script-local catalog indexes: `Capture` is
20 -> 12 bytes; `(function, Capture)` is 24 -> 16. Compile-time layout checks
hold those sizes. No AST/source pointer or semantic store is retained.
Scope ownership, unresolved names, synthetic arguments and class-self captures
keep their existing values and ordering. Pool accounting already uses actual
`size_of`, so retained capacity falls with the representation; the existing
64 MiB cap, explicit release and two-second idle release remain unchanged.

## Focused evidence

Release System/glibc Bowser probes against this session's starting head,
fixed runtime caches seeded, one compiler/Rayon thread. Uses the wait4 helper
and acknowledged `total` perf window; no checkpoint gates or page runs.
Nine alternating pairs on CPU 7, medians:

| Script | Process/window faults | RSS KiB | User/sys ms | Instructions M | Cycles M |
| --- | --- | --- | --- | --- | --- |
| base | 20476/17065 -> 20303/16881 | 85564 -> 84764 | 125.04/44.80 -> 131.91/38.96 | 855.026 -> 851.789 | 637.744 -> 693.895 |
| TypeScript | 28546/22053 -> 28096/21584 | 109764 -> 107620 | 196.97/58.59 -> 191.91/59.69 | 1338.428 -> 1328.182 | 1058.737 -> 1070.530 |

Earlier seven-pair CPU-11 series repeats the fault/instruction reductions:
base window -183, process -194; TypeScript window -452, process -486.
RSS was +0.9%/-0.3%; cycles -1.4%/+21.1%. An initial base-only series had
cycles -8.5%. Host CPUs were 95–100% busy during the repeat. These noisy
cycles do not establish a speedup or recovery of session 13's cycle increase;
the integrator must gate that risk. RSS benefits also vary with allocation
layout. Dom-shim is effectively flat in instructions/faults; its small RSS
varies. Exact emitted sizes are unchanged in the probe output.

The attempted packet-name filtering change was discarded: extra catalog
lookups left faults effectively flat and increased base instructions by 0.28%.

## Validation and remaining work

Focused catalog tests have built and are waiting for the shared unit-test
slot. Final correctness receipts and the agent-path check will replace this
status before handoff. Integrator directories: `language/expressions/arrow-function`
and `language/statements/let` (capture/arguments and lexical ownership).

Largest attributed parse/catalog rows include required live-record writes,
not just avoidable growth. Session 13 already reserved summary lists and
catalog function/scope/binding arrays. `materialize_summary` still builds
headers and reference packets while their input summaries are alive; eager
AST and owned catalog overlap through reachable emission. Syntax handler
per-function temporary tables are the next bounded-reuse candidate.

Streaming still needs an explicit range-emitter/catalog-ID interface. A
validation/declaration pass must fix scopes, captures, hoisting, private names
and deferred spans before bounded statement-range emission. Resetting today's
main arena between statements is invalid while semantic visitors and the
root body borrow it. Keep whole-AST parsing as the fallback. No claim of
beating QuickJS-NG's faults or proving a page-load win is made.
