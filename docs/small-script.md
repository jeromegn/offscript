# Small-script lane: first execution

Baseline `2fc8d02e`, after `git merge test262/trunk`. One deliverable: reduce
first-call bytecode working-set costs and expose execution-only measurements.
**The 1.2x QuickJS-NG first-execution target is not met.** Scheduler improves;
network has no clear end-to-end latency win. Larger preparation remains faster
than QuickJS-NG. Do not spend the next session chasing the tiny-script floor.

## Implementation and cost

First-use bytecode emission previously allocated fresh parse/semantic storage,
rebuilt complete cold child ASTs, and walked arguments references again.
It now leases the existing source-free preparation arena and scope buffers.
Ordinary 2–32 KiB function/arrow bodies preserve their own AST while consuming
validated scope packets for descendants. Full grammar/emission remains the
fallback; methods, constructors and smaller bodies retain the existing parser.
The optional parser offset is local to that parse, disabled by default.

The catalog skips the arguments walk only for an exact matching function with
simple parameters and an unused implicit arguments binding. Non-simple/shadowed
and synthetic cases retain the walk. A test-only oracle runs the original walk
against each shortcut; it caught a parameter-environment shadowing case before
handoff. Existing parameter-shadow regressions now pass both tier settings.

`LazyTotals` separately counts bytecode requests, translation and placement;
zero native compilations therefore no longer hides interpreter preparation.
Clocks/history remain opt-in. The counters add 24 bytes per embedding State.
Scratch retains no AST, source or guest values: existing combined cap 64 MiB per
thread, arena retention cutoff 16 MiB, idle expiry two seconds. The existing body
cache remains bounded to 256 entries / 4 MiB. Leases release temporary state on
failure before full-parser fallback. No unit format or runtime WAT changes.
The comparison executable adds 2,880 text, 8 data and 1,208 BSS bytes (4 KiB).
No standalone resident-memory improvement is claimed.

## Same in-process comparison

`examples/tier0_inline.rs` adds `execute`: compile/link outside the window, then
execute and release the result inside it, for both engines. `prepare` and `run`
retain their original scope. Temporary results use RootScope / JS_FreeValue.
The driver accepts `--modes`; optional guest symbols stay in the worktree.
One persistent realm/process, identical DOM/timer setup and regex warmup,
three compile-only warmups, no timed file I/O, no job/timer draining, no timings
instrumentation. The first sample executes the script for the first time.

Matching test262-profile builds: opt-level 3, thin LTO, debug assertions off,
package `"*"` and `jawsm` opt-level 3, features `http-quickjs,test262-cache`,
through `scripts/agent-cargo.sh`. Seven alternating-order batches, 64 scripts,
CPU 15 under its host measurement lock. Medians, microseconds; B=baseline,
C=candidate, Q=QuickJS-NG. Fixtures/hashes are in `guarded/fixtures.json`.

| Source | Bytes | Prepare C/Q | Steady prepare+run C/Q | First prepare+run B/C/Q | First execution B/C/Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| print(0) | 10 | 8.37/0.82 | 9.24/1.19 | 17.95/17.54/4.00 | 8.77/9.29/3.52 |
| synthetic 2 KiB | 1,997 | 66.51/29.30 | 81.33/31.56 | 103.68/96.56/32.57 | 36.32/30.96/3.88 |
| synthetic 4.7 KiB | 4,727 | 133.68/69.12 | 157.27/72.94 | 194.87/177.42/80.02 | 58.46/46.01/10.71 |
| inline1.js | 116,974 | 942.93/1681.27 | 1083.10/1697.00 | 1063.60/1112.70/1817.39 | 150.66/150.98/86.78 |
| spf.js | 38,482 | 1456.24/2165.63 | 1669.33/2291.82 | 2366.24/2326.47/2297.08 | 853.38/815.27/133.98 |
| scheduler.js | 8,197 | 255.85/390.30 | 333.16/406.42 | 890.12/761.33/460.13 | 620.47/498.23/49.02 |
| network.js | 14,351 | 552.32/764.35 | 649.02/764.78 | 1164.76/1152.03/840.53 | 630.66/594.60/78.56 |
| inline0 context slice | 2,082 | 36.88/23.42 | 42.37/25.21 | 67.45/65.48/27.14 | 23.00/25.10/3.27 |
| inline0 window slice | 101 | 11.28/1.77 | 12.27/2.00 | 24.11/23.61/2.61 | 11.82/11.33/0.82 |

Scheduler first prepare+run falls 14.5%; execution alone 620.47 -> 498.23 us.
Candidate first prepare+run is still 1.65x Q on scheduler and 1.37x on network.
Other small deltas and inline1's first-run variation are not claimed as wins.
Five interleaved cold perf pairs isolate first execution (not compilation):

| Source | Instructions B/C | Window faults B/C |
| --- | ---: | ---: |
| scheduler.js | 4,051,996 / 3,904,133 | 52 / 12 |
| network.js | 6,774,674 / 6,748,316 | 10 / 9 |
| inline-5k.js | 546,285 / 542,134 | 2 / 0 |

Scheduler saves 3.65% instructions and 40 faults (52 -> 12); network is nearly
flat. Opt-in final telemetry: scheduler 8 bytecode requests, about 369 us
translation / 42 us placement; network 17, about 143 / 39 us. No native lazy
compilations. A 24-process cold network profile (369 samples) shows regex-engine
functions and allocation prominently; FIFO/clock overhead also appears, so use
it qualitatively. Forced outer-body streaming helped scheduler (954 -> 685 us)
but slowed network (1213 -> 1329 us), and is not enabled by this change.

## Large payloads and process memory

Matched B/C persistent-realm preparation, three quiet cold pairs, no execution:

| Source | Instructions M B/C | Change | Window faults B/C |
| --- | ---: | ---: | ---: |
| base.js | 954.609 / 954.556 | -0.006% | 7898 / 7905 |
| typescript.js | 1425.179 / 1423.528 | -0.116% | 14575 / 14576 |

Supplied main resolved to `72d20271`, not the merged baseline. Bowser probe,
three pairs: base.js: 901.290M -> 941.228M; typescript.js: 1355.690M -> 1416.907M. These compare different revisions/builds;
use the matched table above to assess this patch. Seeded runtime caches used
absolute paths. Seven process RSS pairs against that supplied main:

| Source | Least peak RSS KiB main/C | Median process faults main/C |
| --- | ---: | ---: |
| warm.js | 34,300 / 33,772 | 2,038 / 2,146 |
| base.js | 63,616 / 64,108 | 10,564 / 10,657 |
| typescript.js | 87,908 / 87,836 | 18,728 / 18,842 |

RSS differences are below the host's 3 MiB noise floor. Current head-to-head
scoreboard, seven runs, same harness/CPU; no causal page-win claim:

| Workload | Wall s C/Q | Least peak MiB C/Q | Process faults C/Q |
| --- | ---: | ---: | ---: |
| prepare base.js | 0.148 / 0.169 | 59.7 / 34.9 | 10,726 / 8,631 |
| prepare typescript.js | 0.244 / 0.248 | 83.2 / 66.2 | 18,901 / 16,665 |
| page (prepare + run) | 0.176 / 0.181 | 66.5 / 35.1 | 11,874 / 8,678 |

## Checks and handoff

- Independent selected corpus: 12 executions at threshold inf, another 12 at 2;
  optimized/unoptimized, zero regressions and no first-use native body compiles.
- Six deferred-emission unit tests pass (parallel parser/scope leases and ABI).
- Focused weak-entry and compact-property units also pass at default settings.
- Ordinary JS regressions: new arguments/capture test and deferred-emission, 2/2.
- Test262 `language/arguments-object`, `language/expressions/arrow-function`:
  1103/1103 at inf with optional passes off, then 1103/1103 with passes on.
- Integrator owns checkpoint gates and broad corpora. No runner/gate changes.

An accidentally unfiltered library run under inf was terminated. A reproduced
weak-entry failure required dynamic compilation unavailable in its native-only
harness; the focused default-setting checks above pass.

Raw evidence: `target/first-run/guarded/results.json`, `counters-final.json`,
`large-matched.json`, `rss-final.json`, `prepare-final/results.json`,
`vsq-final/vs-quickjs.json`, `network-profile.json` and focused test logs.
The deliberately uncached RSS experiment is invalid and excluded above.
Next: profile network's regex compilation/matching and allocation; scheduler
still rebuilds first-call scope/catalog data and performs eight host emission
requests. Reuse validated creation/layout work before adding broader caches.
