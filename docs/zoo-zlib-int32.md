# zlib element coercion cost

The Zoo zlib workload is finite. Its original 90-second timeout was too short;
the previous release comparison is in [zoo-eval-release.md](zoo-eval-release.md)
and [zoo-perf.md](zoo-perf.md). This change targets its remaining execution
cost without changing eager, lazy or tiered policy defaults.

## Cost and implementation

An instruction-sampled profile of the session's release baseline, `4268339b`,
attributes 10.82% to `fs_typedarray_get_f64_fast`, 7.57% to
`fs_element_split_index`, and 8.39% to the local bitwise-OR helper with mask 6.
These are approximate self shares of a whole fixed-call process, including its
dynamic native compilation. The older release profile showed the same costs.

Generated integer-heavy JavaScript repeatedly reads typed-array elements and
immediately applies `| 0`. Previously this passed through an element split pair
and a second helper, then converted the Number to int32. Fixed integer views
over large linear buffers also converted the loaded integer to f64 and back.

The numeric pass now recognizes only an immediate read followed by an adjacent
pure zero literal and bitwise OR. Intervening RHS work, including a comma
expression that returns zero, retains the general path. It replaces an eligible
read and coercion with one helper.
The existing compiler stack Value layout is unchanged: literal detection checks
the adjacent producer instructions, without per-value constant metadata.
Dense numeric arrays retain their existing hole and Number checks. Other reads
still use the original property operation and bitwise OR, preserving getters,
key conversion, proxies, ToNumeric ordering and mixed-BigInt errors.

For a Number typed array, the helper obtains its record and coerces its element.
Its inline fast path loads fixed integer views over LinearBytes directly as
int32. Uint32Array's bits are already the required signed result. It checks the
index, kind, owner, backing representation and view bounds on every access.
Detachment removes LinearBytes storage. Fixed linear buffers cannot shrink.
Floating kinds, small GC-backed storage, shared buffers, tracking views and
unusual indices retain the existing f64 read and integer conversion.

No cache, wrapper, decoded representation, copied payload or retained GC root
is added. At most two helper signatures are created per affected unit, on
demand; the shared runtime does not grow. Numeric element reads were already unboxed, so
the expected benefit is fewer calls, checks and conversions, not a new claim
about allocation traffic or steady resident memory.

## Measurement protocol

Builds use the existing release passthrough through `scripts/agent-cargo.sh`,
with the host build pool, four-job budget and 4 GiB scope. Both the isolated
baseline and candidate are this worktree's release CLI. Frozen main is the
labelled `/data/ferro-agents/probes/ferroscript-main-8b7618cf`; QuickJS-NG is
Zoo's exact published binary. Inputs are the zoo-compare lane's transformed
scripts, unchanged apart from replacing the score harness with one or two
calls for fixed work.

Runtime and top-level unit caches are primed untimed per binary/configuration.
Dynamic native compilation still occurs per process. Fixed execution subtracts
one call from two, cancelling that compilation and initialization. Instructions
are counted with `perf stat -e instructions:u`, pinned to CPU 24. The host is
shared; these counts do not need a quiet-core lock. No unquiet wall or cycle
measurement is used as speed evidence. Peak RSS uses spawnrss, without inheriting
Python's high-water mark; process minor faults are reported separately.

The standard score comparison uses CPU 14 under both host measurement locks,
interleaved with QuickJS-NG. Its score is secondary evidence on this shared host.

## Repeated instruction results

Two interleaved repetitions, instructions for two calls minus one:

| Release CLI | Steady instructions, G |
| --- | ---: |
| Session baseline `4268339b` | 142.247574 |
| Candidate | 136.842182 |
| Frozen main `8b7618cf` | 170.949809 |
| Exact Zoo QuickJS-NG | 86.515051 |

The isolated change saves **3.80%**. The candidate is **19.95% below frozen
main**, including other changes already in the session baseline. It still uses
**1.582 times** QuickJS's instructions. The two candidate counts differ by
0.0012%. Each whole-call process still includes fresh dynamic compilation.

A precompiled-runtime helper prototype saved 5.94%; the final design instead
keeps the shared runtime and unaffected modules unchanged, and creates its
fast path inside each needed unit helper. These prototype results are not
pooled with the final measurements.

The dynamic zlib unit shrinks **845,464 -> 836,401 bytes (-1.07%)**; its serialized
quick native image shrinks **5,952,160 -> 5,895,376 bytes (-0.95%)**. The release
CLI grows **109,336 bytes (+0.135%)**. All twelve setup/run Wasm modules in the
six Zoo instruction workloads are byte-identical; the largest measured
instruction increase is **0.00010%** (two interleaved repetitions, CPU 27).

Three interleaved fixed Closure+jQuery pairs, setup-only instructions subtracted,
CPU 26, runtimes and top-level caches primed untimed:

| CodeLoad mode | Before, G | After, G | Change |
| --- | ---: | ---: | ---: |
| Eager | 5.190041 | 5.193243 | +0.062% |
| Native lazy eval | 3.340665 | 3.342597 | +0.058% |

Both eager dynamic units are byte-identical after removing debug-name sections.
The eager RSS sample's least peaks are 98.85/102.23 MiB; lazy is 74.75/76.59
MiB. Identical controls varied by several MiB between series. There is no
established resident-memory benefit; CodeLoad's compile gap remains.

Three interleaved whole-call zlib memory repetitions give least peaks
**249.55 -> 257.28 MiB**, with wide ranges **249.55-275.69 / 257.28-269.91**.
No RSS improvement is established. Median minor faults fall **70,063 -> 66,461
(-5.14%)**. Frozen main is 268.24 MiB / 72,203 faults; QuickJS is 5.95 MiB /
1,144 faults. These include dynamic compilation, unlike the steady counts.

Standard zlib score medians are **1,296 -> 1,431**, with frozen main **1,312**
and QuickJS **2,246**. Before/after ranges are **1,007-1,600 / 1,246-1,977**.
The observed score increase is noisy; it does not establish a 10.4% causal gain.

## Correctness and limits

The focused JavaScript regression covers all nine original Number typed-array
kinds, small and large storage, nonzero offsets, out-of-range and fractional
indices, unsigned high bits, floats, NaN, infinity, detachment, resizing and
shared buffers. It also covers dense arrays, holes, generic values, observable
key/getter/proxy/conversion ordering, Symbols and mixed BigInts. Indirect eval
is guarded by feature detection so the same fixture runs as a whole module.

Eight focused whole-module cases pass across default/unoptimized configurations.
The encode-checked threshold-2 filter passes all six cases, with 69 interpreter
entries and 37 compilations. The encode-checked CLI fixture passes, including
the observable RHS-effect case. The independently linked threshold-inf filter
also passes all six cases, with zero regressions. No Test262 was run.

Only the literal `read | 0` pattern is fused. Other operators and variable
right operands retain their existing paths. Each read still resolves its
receiver and checks the record, backing storage and index. The largest zlib
functions still use the generic Number ABI for much arithmetic. The remaining
instruction gap is not evidence for switching interpretation or tiering on by
default.

The final whole-call profile still attributes 12.98% of sampled instructions to
the fused element helper and 7.36% to generic bitwise OR. Record/index checks,
generic Number arithmetic and fresh native compilation remain costs. Its
self shares include compilation and are approximate, not steady-only timings.

Raw profiles, drivers, stdout/stderr, build logs and measurements are under
`target/zoo-zlib/`. The profiling-only open shim redirects Wasmtime's hard-coded
perf-map output into that directory; no profiling scratch is written to /tmp.
