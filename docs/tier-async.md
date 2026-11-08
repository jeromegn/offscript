# Asynchronous tier-up lane

Implemented on `agent/tier-async`, measured against `30743a65` and the supplied
main probes. Default execution policy remains unchanged; only `--tiered` opts in.
Synced trunk `aca8f7c0` after implementation. Background units, the encode-checked
focused corpus and the ordinary JS regression pass after that merge.

## Implementation

- Hot interpreted requests use a lazy, bounded Rayon pool, default 1–2 workers.
  Both frontend and full Wasmtime compilation run within that pool. No Store,
  instance or GC reference crosses threads. At most the worker count is in
  flight; the 64-batch Store queue coalesces other work. Overflow interprets.
- Pending entries reuse their heat counter at 256 entries. Existing compiler
  crossings check a completion atomic and install on the Store thread. No new
  back-edge crossing, hot-path allocation or Wasm try region was introduced.
- A newly installed callee enters native code immediately. Active interpreter
  frames and suspended generator/async continuations retain their old state.
- Indexed body slots are agent-wide, matching their IDs and headers. This fixes
  deterministic cross-realm publication traps. Closures retain their own realm,
  scope and identity. Unindexed configurations retain the synchronous fallback
  and realm-local Function wrappers, avoiding new realm roots.
- CLI drains pending work before successful teardown. Embedders get
  `enable_background_tier_up_workers`, `poll_tier_up` and `finish_tier_up`;
  manual dispatch remains available. See `tier0-background-tierup.md`.
- `FERROSCRIPT_TIER_THREADS` overrides the compiler-budget-derived default;
  `FERROSCRIPT_TIER_DETERMINISTIC=1` uses one worker and waits at safe points.
  `FERROSCRIPT_TIER_ASYNC=0` is the synchronous control; `=1` opts test harnesses
  into managed workers. Linux `FERROSCRIPT_TIER_CPUS` sets worker affinity.
- Tiered lazy identity is `tier0-async-agent-body-publication-v120`.

## Measurements

Agent builds use the mandated Test262 profile, whereas supplied main is release.
Their differences cannot be attributed to this patch. The synchronous control
uses the same agent profile and compiler-thread settings. Scores below are cold
Zoo medians of three, original harness, 1800-second timeout. Guest CPU 15;
two managed worker cores 12 and 13; frontend budget 1, global Rayon budget 1.
The matched control and pool runs honored both measurement lock conventions.
These scores precede only the
final cross-realm metadata fix; the Zoo workloads use one realm.

| Score | Supplied main | Synchronous control | Async pool |
| --- | ---: | ---: | ---: |
| Box2D | 929 | 1813 | 4151 |
| Gameboy | 1637 | 3641 | 6038 |
| Mandreel | 694 | 799 | 893 |
| MandreelLatency | 2366 | 2403 | 2967 |
| PdfJS | 3938 | 3080 | 4934 |
| NavierStokes | 3465 | 3506 | 3333 |
| Richards | 1737 | 1816 | 1779 |
| Splay | 4673 | 4625 | 4816 |
| SplayLatency | 3435 | 2912 | 3058 |
| zlib | 1692 | 1697 | 1676 |

Final realm-fix binary, CPU 15, seven interleaved runs, cold script units with
runtime/optional engines seeded for each exact executable identity. Wall and
total process CPU are medians; RSS is the least. CPU includes all threads.

| Metric | Main | Agent sync | Agent async |
| --- | ---: | ---: | ---: |
| Tiered print(0) wall ms | 7.95 | 9.26 | 9.51 |
| Tiered print(0) CPU ms | 6.90 | 8.19 | 8.34 |
| Tiered print(0) RSS KiB | 17092 | 26088 | 26328 |
| Tiered print(0) faults | 1205 | 1435 | 1436 |
| Tiered print(0) private dirty KiB | 7472 | 8180 | 8200 |
| Page wall ms | 161.57 | 201.48 | 199.72 |
| Page CPU ms | 159.57 | 197.60 | 204.71 |
| Page RSS KiB | 65672 | 74672 | 81824 |
| Page faults | 11382 | 11690 | 11124 |
| Page private dirty KiB | 38072 | 39224 | 46520 |

Private dirty is a separate diagnostic snapshot at the top-level boundary;
it is not peak RSS. File-backed private-clean ownership depends on concurrent
mappers and is retained separately in raw smaps. Tiny-script async adds one
fault and 20 KiB private dirty versus the control; no workers start. The page
has no established wall-time win, costs about 7 ms more CPU and 7 MiB more peak
RSS. This feature is a long-turn throughput win, not a preparation-memory win.

Preparation probes were also compared with `rss-measure.py`, `prepare-measure.py`
and `vs-quickjs.py`. Main/agent profile differences dominate those comparisons:
base 0.860G/1.328G instructions, TypeScript 1.265G/2.184G. No preparation win is
claimed. Raw evidence is under `target/tier-async/`: `zoo-before`,
`zoo-sync-stable`, `zoo-pool`, `cli-metrics-realm-final`, `prepare`, `rss-valid`.

## Correctness and handoff

- Six background unit tests pass, including worker budget, lazy startup,
  cancellation/error suppression, unindexed fallback, stale/foreign tickets,
  closure healing and suspended continuations.
- Optimized deterministic Function/generator selection: 1435/1439 pass. The
  four existing cross-realm constructor-error failures reproduce on main.
- Optimized real async `language/` plus `built-ins/Function`: 44430/44483 pass;
  38 runtime failures, 7 traps, 4 unsupported cases and 4 Unicode-eval timeouts.
  All 53 nonpasses reproduce on main; zero passing-main variants regressed.
  Final report: `target/test262-agent/20261108T175535.598358985Z`.
- The focused tier-0 corpus covers background, eval-background and mid-turn
  fixtures in both optimization configurations and deterministic/real modes.
  The encode-checked selection and ordinary JS regression are included.

Integrator Test262 directories: `language/` (including eval-code, class and
generators) and `built-ins/Function`; use threshold 2 with `TIER_ASYNC=1`,
then deterministic mode. Threshold infinity retains the interpreter fast path.

Remaining costs: native-only lazy bodies still block; no OSR accelerates an
already-running frame. Worker compiler views, canonical-name snapshot COW,
directory alias scans and installed native code/data consume memory. Queue and
worker retention are bounded; installed metadata has the Store/function-ID
lifetime. Profile the measured page memory/CPU increase before widening use.
Release-profile and default performance gates belong to the integrator.
