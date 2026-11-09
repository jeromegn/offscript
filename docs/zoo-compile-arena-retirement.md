# Release retired whole-module compiler capacity

The required lane note rejected earlier commit `95740a60`, batch 315:
Crypto compile peak RSS was **+6.0%**, following **+7.5%** in its first pass.
The UTF-16 decoder changed by that commit does not execute in this compile
path. Targeted revalidation found that peak RSS also varies by several MiB
between identical-binary compiles. This change bounds actual unused capacity
at the completed compiler-tree boundary; the gate and its budgets are unchanged.

## Ownership and cost

Whole-module compilation kept the native allocator's retired syntax-tree and
encoder capacity resident while engine linking and Wasm validation allocated
their own buffers. A diagnostic Crypto trace reached **111 MiB** after module
drop. Releasing unused pages from that compiler thread's arena lowered current
RSS to **66 MiB** before linking; validation finished at **75 MiB**. Encoding
still sets the earlier peak. The observed release took 3.9 ms on the shared
host; this diagnostic is not a quiet-core wall-time benchmark.

`backend::finish_with_partition` now asks the existing native allocator to
release unused pages after dropping the module when all these conditions hold:

- Whole-module compilation, rather than a shared unit runtime.
- No requested WAT or text fallback.
- At least 512 KiB of encoded Wasm before engine linking.

The call releases wholly unused pages in the current arena. It preserves live
buffers, other threads' caches and the allocator's existing backend selection.
Unsupported allocator configurations retain the existing no-op behavior.
There is no new cache, root, data representation or persistent format. Runtime
units keep their host's preparation/idle reclamation policy. Smaller artifacts
keep their allocation reserve. The tradeoff is a few more page faults when
later phases allocate again; measured increases remain below 1.9% here.

Experimental instruction-tree changes were backed out: they did not establish
a resident-memory gain. The shipped change is nine lines in `src/backend.rs`.

## Release measurements

Before: frozen source-cache policy cohort, SHA-256
`2c2b133a1b7469c76d6ed5418ca5f3554613b90283bd44f67eae43272428bed8`.
After: `target/zoo-rss-rejection/ferroscript-retire`, SHA-256
`a77894f604bf9a442c987d7708a61e689b20c61e71e5d39e91527035603cab17`.
CLI size **81,308,800 bytes**, **107,376 bytes smaller** than before. Native
binary size is separate from guest/runtime code size and resident memory.

Builds used `scripts/agent-cargo.sh rustc --release --bin ferroscript` under
the host build-slot lock and a 4 GiB scope, four jobs. Every exact executable
and configuration primes its runtime untimed. Instructions are primary;
no quiet wall-time win is claimed. All scratch is under
`target/zoo-rss-rejection/`. The complete
[receipt](benchmarks/zoo-compile-arena-retirement.json) retains samples.

Five interleaved Crypto compiles using the gate's unchanged RSS collection
method, pinned to CPUs 24,25 with the ordinary automatic compiler budget:

| Metric | Own before | After |
| --- | ---: | ---: |
| Least peak RSS, KiB | 120744 | 114092 |
| Peak RSS range, KiB | 120744–121416 | 114092–115288 |
| Median instructions | 2505824592 | 2500948596 |
| Median process faults | 23141 | 23364 |

Least peak falls **5.51%**, instructions **0.195%**; faults increase **0.96%**.
The same run's frozen main is 121748 KiB least. During earlier exact-method
diagnostics its lowest observed sample was 113992 KiB; even the largest fixed
sample is only **1.14%** above that lower observation, within the unchanged 5%
RSS budget. This is focused revalidation of the rejection, not a full merge
queue run.

Three repetitions each, CPU 24, one and two compiler threads, runtime primed:

| Whole-module input | Instructions change, 1 / 2 threads | Least peak MiB before -> after, 2 threads | Fault change, 2 threads |
| --- | ---: | ---: | ---: |
| Minimal | -0.217% / -0.221% | 101.13 -> 101.04 | +0.48% |
| RayTrace | -0.223% / -0.217% | 109.09 -> 105.89 | +1.54% |
| Richards | -0.221% / -0.206% | 106.34 -> 103.45 | +1.73% |
| Navier-Stokes | -0.212% / -0.227% | 103.93 -> 103.80 | +1.62% |
| DeltaBlue | -0.212% / -0.209% | 108.71 -> 105.21 | +1.87% |
| Splay | -0.206% / -0.216% | 104.52 -> 102.55 | +0.29% |
| Crypto | -0.205% / -0.213% | 115.90 -> 111.75 | +1.27% |
| base.js | -0.474% / -0.470% | 1205.66 -> 1211.20 | +0.17% |

Small RSS differences do not establish a reduction. Base's peak is dominated
by earlier preparation/encoding: one thread changes 1204.59 -> 1197.75 MiB,
two threads changes in the other direction. No base peak-RSS win is claimed.
These are **whole-module compile** measurements, not the Bowser tier 0
preparation probe or page-load workload.

## Correctness and limits

All 84 minimal/Zoo control artifacts match byte-for-byte. Base's 12 artifacts
match in every section except the debug `name` section; that variation also
occurs between the baseline's own repetitions. Code, data, types and other
sections are identical. Output sizes do not grow; no unit-format bump applies.

The final release passes **32/32 CLI cases** at eager/eval-only 0/2/inf, **6/6
whole-module cases**, and **18 linked cases each** at encode-checked threshold
2 (971 interpreter entries / 221 compilations) and independently linked inf.
No Test262 was run. Runtime execution policy and eval thresholds are unchanged.

Encoding's live working set, live source/pool data, oversize-arena capacity,
runtime/code mappings and source retained by escaped closures remain costs.
The earlier all-17 policy study remains frozen at its explicitly labelled
binary; this allocator change is measured separately and does not supply a
reason to enable eval tier 0 by default.
