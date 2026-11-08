# Zoo performance lane

Session base: `8b7618cf`; merged documentation/harness-only `78d65466` before handoff.
Measured runtime sources are unchanged by that merge.
Deliverable: remove an avoidable native-compiler buffer copy, with paired
CodeLoad and large-eval measurements. Execution policies and defaults stay unchanged.

## Change and cost model

`vendor/wasmtime-internal-cranelift/src/compiler.rs`, `finish_with_info`, used to
clone each completed `MachBufferFinalized` before dropping its original. This
copies machine-code bytes, relocation records, GC stack maps, exception tables,
source locations and other buffer metadata once per compiled function. The
candidate computes ordinary/CFA unwind records first and transfers the buffer
to `CompiledFunction`; debug value ranges transfer too. Name-map copying stays:
its owning Cranelift API only exposes a shared reference.

Unwind generation still reads the original unpatched buffer. Wasmtime still
finalizes breakpoint patches in its constructor. There is no generated-code,
ABI, unit-format, runtime algorithm, tier-threshold or cache-policy change.
No new process cache, pool or root is introduced. Ownership ends with native
object assembly. Moving the original buffer retains its spare capacity until
then, whereas cloning compacts vectors: lower allocation traffic alone is not
evidence of lower peak RSS. The large-eval check tests this tradeoff.

## Measurements

Five interleaved repetitions, CPU 15 with both measurement locks held. One
compiler/Rayon thread; runtime and driver caches warm, unique evals remain
misses. Fixed work is one Closure+jQuery eval pair, subtracting a zero-eval
driver for instruction counts. RSS uses tools/rss-measure.py/spawnrss (least
peak, median faults). Scores use the original timed Zoo script.

| Configuration | CodeLoad | Net G instructions | Pair peak KiB | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| Before | 232 | 7.780959 | 101,612 | 17,597 |
| Candidate | 237 | 7.771877 | 101,556 | 17,150 |
| Release main control | 337 | 5.236391 | 96,664 | 17,272 |
| Zoo QuickJS-NG | 18,265 | 0.107188 | 4,844 | 647 |

The paired instruction reduction is **0.1167%** (9,082,308 instructions).
The 2.2% median score change is within observed timing noise; no established
throughput win. The 56 KiB peak delta is below the supplied 3 MiB noise floor.
Median faults fell 2.54%, but sample ranges overlap. Pair CPU 832 -> 842 ms and
cycles 3.629 -> 3.930G do not show a timing win. These are agent test262 builds
(JAWSM unoptimized); release main is context, not a same-profile patch effect.

Bowser preparation instruction canaries: base 1.339807 -> 1.339922G,
TypeScript 2.202064 -> 2.202082G (both changes <0.01%); native-shell counts
match. Paired preparation peak KiB/faults: base 62,904/10,201 ->
64,892/10,095; TypeScript 85,080/17,409 -> 87,280/17,322. Peak changes are
below the supplied 3 MiB noise floor. No preparation-memory benefit established.

Three-run head-to-head using tools/vs-quickjs.py, candidate test262 build,
seconds and MiB (context, not patch attribution):

| Workload | Wall F/Q | Peak F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| print(0) preparation | .017/.003 | 34.4/3.5 | 1,717/259 |
| base preparation | .166/.171 | 63.1/35.0 | 10,121/8,631 |
| TypeScript preparation | .276/.253 | 83.1/66.2 | 17,406/16,666 |
| Page | .220/.207 | 70.7/35.1 | 11,790/8,678 |

The main release probe in the adjacent rss-measure control uses 56,236 KiB for
base and 78,660 KiB for TypeScript versus candidate 62,460/84,212 KiB; different
build profiles are material. This experiment does not beat QuickJS on memory.
Large eval: zlib initialization with zero compression loops. Three paired runs
on CPU 15 and six more on CPU 14, both locks held, nine samples per binary.
Total process instructions: 26.876475 -> 26.856243G (**-0.0753%**).
Peak KiB min/median/range: before 256,544/269,700/[256,544,274,440]; after
257,984/265,488/[257,984,274,224]. The overlapping ranges and 1,440 KiB minimum
increase establish no RSS win. Median faults: 70,937 -> 69,555 (-1.95%).
The CPU-14 repeat alone gives median 70,462.5 -> 68,463.5 faults; this remains
allocation/page-fault evidence, not evidence of a smaller resident footprint.

New frame-pointer attribution: eight fresh eval pairs per process, one thread,
CPU 14, both locks held. Before/after captures have 5,541/5,474 cycle samples;
5,538/5,470 contain multiple frames (>99.9%). Inclusive caller shares:
register allocation 32.43/31.93%, safepoint analysis/rewrite 8.05/8.11%, native
finalization (`finish_with_info`) 52.90/53.05%, numeric locals 6.14/6.12%.
Categories overlap; safepoint translation occurs outside finalization. These
are attribution builds, not performance comparisons. The earlier 1.33% leaf
share understated safepoint work. Current backtracking allocation and safepoint
algorithms are unchanged.

## Correctness and boundaries

- CLI and preparation probe build via `scripts/agent-cargo.sh`.
- `quick_units_link_serialize_and_run`: 1 pass (full/quick compilation,
  serialization/deserialization, runtime linking, execution).
- `gc-compaction` and `oxc-eager-dynamic-boundary`: 4 passes across
  `default,unoptimized` JS configurations.
- Test262 `language/eval-code/indirect`: all 118 variants pass without
  optional optimization passes and all 118 pass with
  `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.
- Cached native text matches byte for byte: 20 artifacts, 20,004,864 bytes.
- Protected-path and whitespace checks pass. No checkpoint gates run.
- Integrator Test262 selections: `language/eval-code/indirect`,
  `built-ins/Function`.

## Prior result and remaining work

The previous session (`cba4b860`) measured all 17 scores. Plain `--lazy` does
not defer ordinary eval or Function bodies; CodeLoad instruction cost changes
by less than 0.02%. The all-score lazy/eager geomean was 0.912, and 0.909 for
the other 16. Prior eval create/first-call latency was 54/<1 ms under
plain lazy versus 13/45 ms under tiered 1/full; the fixed-pair peaks were
108,584 KiB eager and 108,056 KiB lazy (within noise). Tiered 1/full moves
compilation to the first call but compiles nested bodies of a called IIFE
eagerly. Do not change defaults from those data.

Prior zlib runs completed in 95--110 s (QuickJS 67--69 s), beyond the old
90-second timeout; no infinite-loop regression was found. This session's
zero-compression zlib driver isolates compilation and initialization, not the
Zoo zlib score. Prior tiered-loss attribution remains synchronous promotion,
quick-tier native quality and no OSR for an already-running long call on
Box2D/Gameboy/Mandreel/PdfJS; execution policy is unchanged here.

This patch cannot close the roughly 60--80x CodeLoad gap. Native compilation
remains the largest cost; removing just finalization's 53% would yield at most
about 2.1x on this fixed workload. Next: evaluate native lazy nested bodies in
eval/Function behind a flag, preserving captured dynamic environments, source
reflection, identity and eager fallback. The new caller stacks also support
focused investigation of register allocation and safepoint liveness.

Raw results and reproduction helpers: `target/zoo-native/measure.py`,
`extra.py`, `repeat-large.py`, `profile.py`, alongside their JSON, perf captures,
and logs. The normal rebuild's text/rodata/data match the measured candidate.
