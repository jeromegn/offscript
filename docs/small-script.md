# Small-script lane: avoid repeated first-use work

Base `4fc7353a` is the merged `test262/trunk`. The 1.2x first-execution goal
remains unmet. This is a modest instruction-count win; no general wall-time,
RSS or fault saving is claimed.

## Implementation and cost

A fresh Function stores its name/arity compactly. Reading inherited names such
as `call` previously materialized its map, descriptors and constructor prototype.
Named reads now prove absence without allocation outside the five lazy own keys
(`name`, `length`, `prototype`, `caller`, `arguments`). Both compact receivers and
existing dictionaries reuse the original inherited-holder hint. The ordinary
walk preserves the original receiver through getters and Proxy prototypes.
Unknown computed names, lazy metadata, mutation and reflection retain the full
path, including property ordering, own shadowing, deletion and foreign realms.

First-call bytecode emission still reparses and rebuilds binding/reference IDs.
Its linked-program cache now skips the semantic early-error checker because the
program already passed it. The general `emit` entry keeps checking; unvalidated
source must use that entry. The existing bytecode oracle now compares checked
and validated emission on valid scope, argument, pattern and Unicode cases.
The strict reserved generator-name rejection remains covered by its unit test
and by a guarded eval regression checking original linked-source admission.

No new cache, source owner or roots: the existing emitted-body cache remains
bounded at 256 entries / 4 MiB. Lookup bookkeeping adds one i32 local. Reflection
materializes the usual private maps; function/prototype identity stays per
function. Strict/contextual reparses still make a bounded temporary source copy
(up to 32 KiB), and parsing, scopes, catalog work and placement remain. Unit
format and tiered cache identity are unchanged.

## Persistent-realm comparison

B/C/Q = matched baseline / final candidate / vendored QuickJS-NG library.
Both Ferro builds use opt-level 3 (including packages and jawsm), thin LTO,
debug assertions off, `http-quickjs,test262-cache`; built through agent-cargo.
`inline-compare.py`: identical DOM/timer/RegExp setup outside measurement,
three compile-only warmups, eleven alternating batches of 64, no execution
warmup, CPU 15 under its measurement lock with both SMT siblings excluded from
our builds/tests. Compile-only handles/results are freed in their windows.
Each process owns one engine/realm. First execution is timed after preparation.
Medians in microseconds; every cell B/C/Q.

| Source | Bytes | Prepare | Steady prepare+run | First prepare+run | First execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| print.js | 10 | 8.3/8.3/0.8 | 9.2/9.2/1.2 | 17.5/17.9/4.3 | 8.2/8.1/3.3 |
| inline-2k.js | 1,997 | 66.0/65.4/29.4 | 80.8/80.8/31.6 | 98.9/97.4/32.5 | 31.2/31.6/3.8 |
| inline-5k.js | 4,727 | 130.8/129.9/68.3 | 151.8/151.1/72.4 | 171.1/179.5/78.1 | 45.4/45.5/10.3 |
| inline1.js | 116,974 | 962.6/964.8/1681.6 | 1076.8/1080.7/1681.6 | 1096.1/1115.7/1767.5 | 143.5/144.2/89.7 |
| spf.js | 38,482 | 1417.3/1422.0/2131.8 | 1569.3/1572.5/2130.4 | 1889.2/1855.7/2180.9 | 435.5/430.7/126.7 |
| scheduler.js | 8,197 | 333.2/335.3/379.3 | 390.0/391.9/396.5 | 544.1/549.6/449.9 | 198.0/199.7/47.4 |
| network.js | 14,351 | 525.7/528.7/739.4 | 606.8/608.9/737.3 | 772.7/772.3/792.2 | 248.5/247.8/71.9 |
| inline0-innertube_context.js | 2,082 | 35.2/35.1/22.4 | 40.2/40.8/24.0 | 59.9/60.0/25.4 | 19.8/20.1/3.1 |
| inline0-window.js | 101 | 10.9/10.8/1.7 | 11.7/11.8/2.0 | 22.7/23.0/2.6 | 10.5/10.8/0.8 |

These timings do not show a reliable startup improvement. Scheduler remains
4.2x Q, network 3.4x, SPF 3.4x on first execution. Nine prewarmed-bytecode,
fresh-realm scheduler controls are 95.9/97.2/48.6 us: even removing cold body
translation leaves a roughly 2x execution gap. This is a diagnostic control,
not a cold first-execution result. Earlier zero-compile-warmup controls also
showed small, inconsistent first-execution timing changes.

Seven interleaved perf triples on the final binaries, first execution only:

| Source | Instructions B/C | Cycles B/C | Minor faults B/C |
| --- | ---: | ---: | ---: |
| scheduler.js | 1,521,270/1,510,150 (-0.73%) | 1,039,336/997,080 | 6/3 |
| network.js | 1,658,129/1,642,805 (-0.92%) | 1,284,379/1,273,055 | 9/6 |
| spf.js | 3,192,360/3,169,927 (-0.70%) | 2,081,307/1,956,240 | 26/23 |

Instruction savings repeat across CPU 14/15 runs. Cycle/time deltas varied;
earlier control builds also did not reproduce the three-fault difference.
Do not interpret the final fault cells as a general memory improvement.
First prepare+run instruction savings are only 0.15–0.30%.
Telemetry counted 7/17/28 first-call bodies for scheduler/network/SPF; translation
was about 90/133/190 us. Rebuilding their validated scope facts remains a cost.

## Footprint and large-script controls

All primary linear-memory before/after ranges match for every fixture/mode.
This excludes the Wasm GC heap and host memory. Seven process runs, least peak
RSS KiB / median faults B/C:

| Source | Peak RSS KiB B/C | Faults B/C |
| --- | ---: | ---: |
| warm.js | 31,328/30,400 | 1,749/1,744 |
| scheduler.js | 31,892/30,944 | 1,804/1,799 |
| base.js | 61,184/60,672 | 10,210/10,231 |
| typescript.js | 84,876/83,844 | 17,875/17,856 |

All RSS differences are below the host's ~3 MiB noise floor. Shared runtime Wasm
is 1,561,256 -> 1,561,363 bytes (+107); serialized native image stays 9,551,336
and its allocated text section stays 6,062,080 bytes. CLI Rust text grows 852
bytes (+0.001%), BSS 3,264; probe text grows 4,208 (+0.008%), BSS falls 128.
Data sections are unchanged. No RSS reduction is claimed from fewer allocations.
Three matched preparation counter pairs change base/TypeScript instructions by
under 0.04% in both CLI/Bowser configs (Bowser B/C: 908,543,430/908,595,012 and
1,380,994,252/1,380,864,968).

Provided `*-main` still point to older `52039e5e`, so these comparisons include
trunk/build differences. Final Bowser preparation main/C: base
866,615,513/908,495,505 instructions; TypeScript 1,314,694,145/1,380,784,791.
Main/C RSS KiB: print 31,680/32,080, base 61,732/62,224, TS 85,020/85,732;
faults 1,602/1,685, 9,996/10,096, 17,638/17,821. These are not patch effects.
`vs-quickjs.py` final C/Q wall seconds: print .011/.002, base .123/.151,
TS .184/.222, page .141/.159. C/Q peak RSS MB: 30.0/3.5, 55.5/34.9,
81.0/66.2, 66.9/35.1. Separate older-main page run was .160 s. A 15-pair
matched page repeat before the final host-only contract split was .146/.146 s;
no causal page-time improvement is claimed.

## Validation and next step

- New whole-module regression: 2/2 compiler variants; agent-built executable
  run under the shared unit pool / 8 GiB scope after cancelling redundant CLI
  alias builds. Final CLI whole/runtime/module and tiered-inf runs match stdout.
- Final focused emitter unit tests: 7/7, including checked-source rejection and
  checked/validated bytecode equivalence.
- Final independent corpus at inf: two selected files, both compiler settings,
  4/4 cases, zero native bodies, contexts or heat promotions.
- Final encode-checked corpus at 2: same 4/4, 64 interpreter entries, 18 native
  compilations, zero failures.
- Test262 `built-ins/Function/prototype` and `language/expressions/function`:
  1,086/1,086 variants with optional optimization off, then 1,086/1,086 on.
- `scripts/agents.py check --path .` and `git diff --check`: pass.

Gate the two Test262 directories above. The validated cache's source/strictness
provenance is the key maintenance constraint; general callers must retain checks.
Next: profile the prewarmed fresh-realm execution floor (97 vs Q's 49 us) before
expanding eager work or retaining more scope metadata. Binding/property
allocation and dispatch need attribution; removing the remaining cold parser
cost alone cannot reach 1.2x. Direct reads of packed function metadata may avoid
more materialization, especially through bind, but need separate measurement.

Evidence: `target/inline-first/` contains matched binaries and scripts. Use
`compare-final/`, `counters-final.json`, `prewarmed-final/`, `rss-final.json`,
`prepare-final/`, `rss-main-final.json`, `prepare-main-final/`, `vsq-final/`, and
`check-*-final.log`. Early timing screens with the old SMT mask are excluded.
Final Test262 reports: `20261108T103434.487417343Z` (off),
`20261108T103440.767901778Z` (on). No checkpoint gates or push were run.
