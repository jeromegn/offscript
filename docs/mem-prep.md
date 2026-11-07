# Preparation memory: bounded AST header lists

Branch `agent/mem-prep`; starting head `49f8546a` (session 11 `10148a0a`
merged with main `edfcaee8`). Frozen reference probe:
`/data/ferro-agents/probes/tier0_prepare-main-edfcaee8`.
Receipts, diagnostic sources and rejected experiments: `target/mem-prep-session12/`.
No runtime/unit format, setup, placement, encoding or cache identity change.

## Cost and implementation

Parameter/declarator headers are inline elements of monotonic-arena vectors.
Geometric growth retains their old buffers until the script completes. Many
small lists therefore cost more than their final payload, even after function
body summaries remove executable interiors.

`AstList` collects at most 16 headers in an ordinary temporary vector, then
moves them into one exact-size arena allocation. On the seventeenth header it
switches to the existing arena-growth path; finishing a long list never makes
a source-sized temporary copy. Formal-parameter and ordinary variable-declaration
lists use it. Child-summary parameter lists reserve their already-known length.
Parsing order, name/scope analysis and AST traversal remain unchanged.

Temporary capacity is bounded to 16 items per active list (1,152 bytes for
formal parameters, 896 for declarators, excluding allocator rounding). Nested
initializers can have several active lists. Temporaries die as each list is
finished; no pool, cache or source root is added. Each helper adds 32 stack
bytes above the old arena-vector header. For short lists there is one
extra bulk header move and temporary allocator traffic; emitted payloads are
moved, not cloned. Long lists preserve the general fallback.

## Attribution

Decimal MB, actual arena use; diagnostic visitors are absent from shipping code.

| Structure | Session start | Final |
| --- | ---: | ---: |
| Base AST arena used | 22.400 | 21.293 |
| Base deferred-body AST unions | 3.845 | 3.822 |
| Base other AST/headers/growth residual | 18.555 | 17.471 |
| TypeScript AST arena used | 22.312 | 20.803 |
| TypeScript deferred-body AST unions | 5.153 | 5.082 |

A scratch-only visitor unions node/list address ranges, avoiding double-counting
inline children. Starting base: 19.505 MB reachable nodes/list capacity,
including 0.685 MB spare list capacity. The remaining 2.895 MB of its 22.400 MB
arena use includes abandoned buffers, decoded strings, alignment and parser
temporaries; it is not all growth waste. Live list capacity totals 3.802 MB.
Largest reachable categories: static member expressions 2.610 MB, identifier
references 1.513 MB, parameter lists 1.472 MB (0.182 MB spare), function headers
1.214 MB and call expressions 1.075 MB. These overlap deferred-body attribution.

The final cut removes 1.107 MB from base and 1.509 MB from TypeScript, chiefly
outside deferred interiors. Semantic layouts and the 64 MiB warm-pool/idle/host
release policy remain unchanged. Unit bytes stay 1,474,461 / 1,936,529;
shared native entry remains 4,096 bytes. Probe ELF text grows 19,444 bytes
(+0.037%); this is fixed native compiler code, not per-script Wasm output.

## Measurements

Release probes, CPU 11, one compiler thread, separately seeded runtime caches,
five interleaved processes. Preparation counts are total-window instructions
and cycles; RSS/faults are whole-process wait4 medians. Warm means
`PROBE_REPEAT=2`, fresh realm per iteration. Own builds/tests were stopped for
measurements. Shared-host cycles and wall time remain noisy.

| Reference / workload | Instructions M before → after | Cycles M before → after | Faults before → after | RSS KiB before → after |
| --- | ---: | ---: | ---: | ---: |
| main / cold base | 889.751 → 856.985 | 634.853 → 589.245 | 22,440 → 21,136 | 90,340 → 86,152 |
| main / cold TS | 1364.908 → 1344.221 | 961.804 → 939.512 | 33,574 → 32,470 | 118,004 → 117,580 |
| main / twice base | 1778.183 → 1712.559 | 1113.490 → 1016.986 | 28,429 → 25,921 | 101,944 → 94,876 |
| main / twice TS | 2737.717 → 2697.750 | 1766.320 → 1705.272 | 41,535 → 39,777 | 141,844 → 137,024 |
| head / cold base | 850.568 → 856.943 | 505.617 → 503.868 | 21,499 → 21,205 | 85,448 → 84,472 |
| head / cold TS | 1334.546 → 1344.150 | 838.192 → 843.264 | 32,916 → 32,530 | 115,696 → 115,668 |
| head / twice base | 1699.947 → 1712.615 | 1015.247 → 1000.696 | 26,994 → 26,025 | 96,716 → 94,280 |
| head / twice TS | 2678.360 → 2697.628 | 1693.152 → 1682.974 | 40,571 → 39,772 | 137,148 → 135,436 |

Against session head, instructions cost +0.75% base / +0.72% TypeScript.
Warm faults fall 3.59% / 1.97%, RSS 2.52% / 1.25%; cycles show no slowdown
in these pairs. A separate nine-process warm RSS repeat gives base
96,036 → 94,220 KiB (-1.89%) and TypeScript 136,652 → 135,692 (-0.70%);
faults 26,840 → 25,896 and 40,516 → 39,751. Cold TypeScript RSS is flat.
Dom-shim cold/warm instructions rise 1.35%/1.51% against head, cycles
1.91%/0.31%, and RSS 1.05%/0.86%; no small-script memory win is claimed.

One separately seeded cached TypeScript phase diagnostic shows first emission
peak 110 → 108 MiB and second setup RSS 127 → 124 MiB. Warm setup still
exceeds emission RSS; AST residency is not the only remaining peak cost.

## TypeScript RSS investigation

The historical repeated-worker +3.9% RSS observation had lower live heap and
retained capacity already. It does not reproduce against merged main in the
starting-head five-run pair: 142,836 -> 140,168 KiB (-1.9%). That comparison
includes main's new purge boundaries; it does not isolate the old cause.

TypeScript reserves 32,768 symbol headers and needs 52,257; bump growth retains
1.311 MB of old headers. Moving their outer stores to reusable ordinary vectors
reduced semantic reserved capacity 23.933 -> 13.963 MB cold and 17.637 -> 13.963 MB
warm, but cold RSS rose 1–3% in isolated pairs. Dropped that experiment: lower
live/reserved capacity did not establish a resident-memory win. A summary-only
reservation floor was also dropped: packets retain only 4,596 declarations on
TypeScript, insufficient to estimate its eager/header bindings. No new guessed
semantic reservation multiplier is shipped.

## Correctness and next step

- New header-list regression passes in both whole-module configurations.
- Independently linked header-list corpus: two optimization variants at inf,
  zero failures, heat promotions, first-use contexts or native bodies.
- Test262 threshold 2, both optimization settings: 930 variants each, 928 pass.
  Two existing sloppy failures also fail frozen main at threshold 2:
  arrow-function/eval-var-scope-syntax-err.js and scope-body-lex-distinct.js.
  Final reports: `20261106T233204.597730128Z` /
  `20261106T233215.859811019Z` under `target/test262-agent/`.
- Integrator directories: `language/statements/let` and
  `language/expressions/arrow-function`.
- `scripts/agents.py check --path .` and `git diff --check` pass.


Next: attribute setup/allocator dirty-page retention alongside abandoned
statement/argument list buffers, separately from strings
and padding. Static-member header compaction would touch shared oxc layouts and
generated visitors; benchmark that broader change before proposing it. The
remaining 17.471 MB base residual includes necessary eager nodes and headers.
Allocator dirty-page retention still limits how much AST savings reduce RSS.
No protected ledgers, runner, adapter, gate or agent scripts changed; no push.
