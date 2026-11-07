# Preparation memory: compact captures and eager fallback

Branch `agent/mem-prep`, starting at `558bcebc`. Scratch receipts are under
`target/mem-prep-session14/`. No runtime/unit format, cache identity, pool
policy or generated Wasm changes.

## Cost and implementation

Capture records are written per cross-closure reference, sorted/deduplicated,
expanded through enclosing functions, then copied into the final catalog.
The two optional indexes previously used eight bytes each. First use the existing
non-max index types, then encode optional script-local indexes as scalars: `Capture` is
20 -> 12 bytes; `(function, Capture)` is 24 -> 16. Compile-time layout checks
hold those sizes. Zero encodes absence; index + 1 encodes presence, preserving Option ordering
without optional-value comparisons in the sorts. No AST/source pointer or
semantic store is retained.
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

Seven CPU-7 pairs of scalar ordering versus non-max Options (same layout):
base process/window faults 20306/16886 -> 20330/16884, RSS 84808 -> 84344 KiB,
user/sys 122.01/39.00 -> 119.29/40.92 ms; instructions 851.817 -> 851.082 M,
cycles 655.176 -> 648.128 M. TypeScript faults 28071/21602 -> 28087/21582,
RSS 107908 -> 107840 KiB, user/sys 202.00/54.69 -> 195.54/58.71 ms;
instructions 1328.107 -> 1326.662 M, cycles 968.465 -> 969.303 M.
This establishes a small instruction reduction, not a further memory win.

A bounded parser-local map-reuse experiment was also discarded: faults stayed
flat and instructions rose ~0.2%. glibc already reuses much of this storage;
clearing and traversing formerly larger hash tables offset allocator savings.

The attempted packet-name filtering change was discarded: extra catalog
lookups left faults effectively flat and increased base instructions by 0.28%.

## Avoid unsupported-body AST copies

In syntax-only mode, a rejected body now returns immediately to the enclosing
full parser. Previously it could construct and validate a scratch AST, then
clone it into the main arena when it was not summary-eligible. Normal parsing
and the script's final semantic pass validate it once in its actual context.
Validated child summaries remain cached for the eager parent; unsupported
children still take the general grammar. The explicit AST-summary mode
(`FERROSCRIPT_PREPARSE_AST`) is unchanged. No early error is suppressed.
This also avoids inflated identifier hints from cloned scratch headers.

Seven release CPU-7 pairs versus scalar captures:

| Script | Process/window faults | RSS KiB | User/sys ms | Instructions M | Cycles M |
| --- | --- | --- | --- | --- | --- |
| base | 20283/16886 -> 20197/16806 | 82448 -> 82748 | 216.00/61.71 -> 206.60/63.55 | 851.017 -> 834.828 | 1067.337 -> 1029.200 |
| TypeScript | 28049/21581 -> 27962/21550 | 105300 -> 105792 | 233.05/60.90 -> 207.10/60.55 | 1326.554 -> 1285.031 | 1336.631 -> 1283.071 |

Instructions fall 1.90%/3.13%, cycles 3.57%/4.01% in this series; RSS is
+0.36%/+0.47%. This supports the expected CPU benefit, not a major live-AST
memory reduction. The larger eager AST remains through reachable emission.

## Validation and remaining work

Seven focused summary/oracle/early-error tests pass. Catalog and linked
regression checks are queued. Final receipts will replace this status before
handoff. Integrator directories: `language/expressions/arrow-function`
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
