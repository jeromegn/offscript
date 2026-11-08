# Small-script lane: cache runtime global handles

Baseline: `e8e8765e` (already up to date after `git merge test262/trunk`).
The supplied main probes resolved to `92eb6800` during measurement.

The shared interpreter entry already removes per-script native compilation.
Its remaining linker repeatedly formatted global export names and searched
Wasmtime's export/atom tables. A controlled `task-clock:u` profile of 2,000
tiny preparations attributed 4.30% to `StringPool::get_atom` and 4.16% to
`ModuleExports::get` (self CPU; not all of this belongs to global access).

`dynamic::State` now lazily caches the linker's 21 global handles in enum-indexed
slots. Reads still fetch each mutable global's current value. Another runtime
instance bypasses the cache; replacing/dropping State discards it. The array is
504 bytes on this host, plus an optional pointer in State and allocator overhead.
There are no cached names, source bytes, values, or additional Store roots.
Successful accesses allocate nothing after the first array allocation.
The CLI grew 7,040 bytes (0.008%); the probe grew 6,560 bytes. Unit/Wasm formats,
cache identities, bytecode, interpreter entry code and source records are unchanged.

## Measurements

Release-equivalent builds used `scripts/agent-cargo.sh`, opt-level 3, thin LTO,
optimized dependencies/JAWSM, assertions and incremental compilation disabled.
Both baseline and candidate used identical settings. Measurements held the
host-wide CPU lock and ran on CPU 15; the first batch used CPU 14.

`FERROSCRIPT_TIMINGS=1` reads `/proc` and resets memory accounting at each nested
phase. It reported about 1.7 ms for a warm tiny script whose preparation actually
took tens of microseconds. Keep it unset for these timings. The probe now supports
`PROBE_REPEAT_SAME_REALM=1`, `PROBE_RUN_EACH=1` (execution outside counters), and
`PROBE_LINK_TIMINGS=1` (lightweight captured native/link phases).

For a warmed persistent realm, run the probe under the CPU lock with:

```sh
PROBE_CONFIG=bowser FERROSCRIPT_QUICK_UNITS=1 PROBE_WARM_PREPARE=1 \
PROBE_REPEAT=64 PROBE_REPEAT_SAME_REALM=1 PROBE_RUN_EACH=1 \
PROBE_LINK_TIMINGS=1 target/test262/examples/tier0_prepare source.js total
```

Use an absolute `FERROSCRIPT_CACHE_DIR`; omit `FERROSCRIPT_TIMINGS`.

Persistent-realm measurements: nine alternating-order process pairs, 64 scripts
per process, compiler prewarmed, first three preparations omitted from wall-time
medians. Sources beyond `print(0)` are synthetic configuration/function fixtures.
Matched instruction counts cover 64 preparation windows, including the first
link; execution is excluded. Instruction counts include perf-control overhead.

| Source bytes | Total µs before / after | Link µs before / after | Instructions/script before / after |
| ---: | ---: | ---: | ---: |
| 10 (`print(0)`) | 16.10 / 14.59 | 8.39 / 7.02 | 137,446 / 120,655 |
| 116 | 25.10 / 26.26 | 9.68 / 9.10 | 188,567 / 170,324 |
| 1,997 | 72.23 / 74.30 | 12.14 / 10.58 | 762,819 / 745,336 |
| 4,727 | 134.66 / 136.15 | 16.76 / 14.93 | 1,609,926 / 1,594,074 |

For `print(0)`, frontend/native/link were 6.88/0.36/8.39 µs before and
7.11/0.35/7.02 µs after. Captured phase medians use each process's final script,
whereas total medians use all steady scripts. The earlier CPU-14 batch also
reduced tiny-script instructions by approximately 17,000 and print preparation
from 16.2 to 14.8 µs. Larger fixtures' total clocks did not improve; matched cycles
on CPU 15 changed by +0.8%, +1.0%, and -0.6% respectively. Claim a linker and
instruction-count improvement, not a general frontend or wall-time improvement.
All four warm preparation times already satisfy the lane targets.

Matched cold Bowser preparation, three alternating pairs (`prepare-measure.py`):
base instructions 923.336M -> 923.456M (+0.013%); TypeScript
1,388.624M -> 1,388.728M (+0.008%). Nine-pair `rss-measure.py` against the same
baseline gave base process CPU 131.23 -> 128.57 ms and TypeScript
213.49 -> 210.89 ms. Faults were 10,735 -> 10,724 and 18,922 -> 18,904.
RSS differences were below 3 MiB; no resident-memory reduction is claimed.

Page (`dom-shim + base + check`), nine alternating current-baseline/candidate
pairs with runtime caches warm and script units cold: median wall
263.27 -> 262.44 ms; least RSS 64,264 -> 65,280 KiB (noise); faults
11,782 -> 11,787. One matched whole-process counter pair gave instructions
1.241741G -> 1.236912G (-0.39%) and cycles 1.056635G -> 1.086032G (+2.8%).
Process CPU medians varied (239.36 -> 261.43 ms); do not claim a page CPU win.

Also ran `rss-measure.py` and `vs-quickjs.py` against the supplied main binaries.
The initial RSS attempt used a relative cache path, disabling the cache; discard
`rss.log`/`rss.json`. Valid results use absolute cache paths (`rss-warm`).
Sequential head-to-head runs had substantial wall-time variation; use the
interleaved current-baseline comparisons to judge this change.

Raw local evidence: `target/small-script/inline-repeat15-results.json`,
`preparation/results.json`, `rss-current.json`, `rss-warm.json`,
`page-current/result.json`, `vsq-{main,after}/vs-quickjs.json`, and `profile/perf.data`.

## Correctness and handoff

- Six focused runtime-import tests pass, including live global mutation,
  writes through cached handles, runtime identity, State replacement, and missing
  exports. Measured array layout is 21 slots / 504 bytes.
- Encode-checked independent corpus selection: `tier0-linked-global-state`,
  `tier0-direct-preparation`, `tier0-eval-expressions`; six cases each at thresholds
  2 and infinity, both compiler variants, zero regressions. Infinity reports no
  native heat promotions or first-use native compilation.
- `language/global-code` and `language/eval-code`: 529/529 baseline and candidate,
  threshold 2, without optional optimizations; candidate 529/529 optimized too.
- New JS regression preserves 48 eval closures while names/directories grow,
  checks source reflection and strict exception recovery, and guards eval for
  ordinary whole-module execution. The selected `js_regressions` case passes
  in both default and unoptimized whole-module configurations (2/2).
- `scripts/agents.py check --path .` and staged whitespace checks pass.
- Integrator Test262 directories: `language/global-code`,
  `language/statements/function`, `language/eval-code`,
  `built-ins/Function/prototype/toString`.

Remaining costs: per-script data/descriptor allocation, relocation, fixed shell
instantiation and two relocation globals. Classic scripts still grow linear
memory by at least one 64 KiB page each; arena packing deserves a separate,
measured change preserving delayed entries and older closures. This cache does
not alter those lifetimes or eliminate per-script Wasm instances.
