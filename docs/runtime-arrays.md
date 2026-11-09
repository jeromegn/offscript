# Runtime arrays lane

## Scope and cost model

Own typed arrays, indexed elements and ordinary Array reads/writes. The initial
20-workload profile attributes 19.43G guest instructions to typed-array reads,
13.06G to numeric-index reads and 11.24G to split-index reads. Reads recur per
element; optimize dispatch and index validation before changing storage layouts.

## Protocol

`scripts/runtime-loop.sh` builds through agent-cargo; private snapshots, inputs,
precompiled runtimes, untimed script-cache priming, perf data and exact counts live
in `target/runtime-loop-work/`. Twenty workloads run concurrently on CPUs 20–29.
Primary metric: exact process instructions (`perf stat -e instructions:u`). Guest
self counts use instruction-period samples; calls/instructions per call are N/A.
This is a shared host; no unlocked wall-time claim is made. Cold runtime compilation
is excluded. Frozen main is `/data/ferro-agents/probes/ferroscript-main-9ac4339f`.

Loop/release validation: all nine precompiled native `.text` section hashes match
exactly for the first split-reader candidate. The baseline is source fd7aedb0.
Inherited improvements relative to frozen main are not attributed to this lane.

## Stable changes

| Change | Isolated result | Native helper size |
| --- | --- | --- |
| Split element dispatch and signed index validation | 281.2382G → 278.3265G (-1.04%) matrix; zlib -1.74%; Navier-Stokes -3.73%; spectral-norm -1.63% | split index 1,048 → 824 bytes |
| Typed-array signed index | 278.3265G → 274.9405G (-1.22%) matrix; zlib -1.50%; mandreel -1.51% | getter 1,952 → 1,877 bytes |
| Width-specific stores | 274.9405G → 274.6415G (-0.11%) matrix; Float32 micro -2.90% | setter 9,328 → 4,144 bytes |
| Large linear split reads | 274.6415G → 271.5380G (-1.13%) matrix; zlib -2.03% | split index 824 → 1,568 bytes |
| Numeric Array stores | 271.5380G → 270.3778G (-0.43%) matrix; Navier-Stokes -2.55%; crypto -1.30% | setter 1,320 → 1,176 bytes |
| Numeric-store fallback boxing | normal matrix +0.005%; inlining-disabled Object-store micro -1.13% | setter 1,176 → 1,184 bytes |

Cast branches reuse receiver references. Signed saturated conversion plus an
unsigned length check and exact f64 round-trip replaces floor/range/trapping
conversion in dense Array reads. Negative, fractional, NaN, infinite and oversized
keys retain the general fallback; -0 remains index zero. Typed reads keep the
existing NaN/BigInt/DataView fallback. Native inspection showed Cranelift already
inlined the old intermediary, so no native call removal is claimed.

The initial dispatch-only prototype regressed Navier-Stokes 0.9%; it was refined
before committing. No layouts, caches, roots, payload copies or allocations are
added. This change reduces instructions/code; it does not establish an RSS win.

Signed saturation also replaces unsigned conversion in typed-array fast get/set.
All storage branches retain unsigned bounds checks, which reject negative indices.
The conversion itself makes no allocation; exceptional values use the unchanged
general paths. Sixteen focused typed-array regression variants pass.

Width-specific stores directly encode Float32, use integer-only modulo fallback
for integer kinds, and keep clamping in byte stores. The core runtime native
`.text` shrinks 8,638,464 → 8,630,272 bytes (two pages). Twelve focused variants
pass. A one-million-store Float32 micro (small GC and large linear storage),
untimed runtime/script priming, CPU 26, three interleaved runs: median instructions
517,685,762 → 502,684,848 (-2.90%); both produce 127742832. This does not prove a
peak-RSS decrease.

Rejected: reorder numeric-index receiver dispatch, 274.9405G → 274.9631G (+0.01%)
and helper +128 bytes. Its page outlier was bimodal: five interleaved repeats
gave medians 439.734M before / 439.023M candidate. Reverted, raw label
`arrays-get-dispatch`. Native zlib annotations show much of fs_get_numeric_index
is inlined Number boxing/pool-index conversion; that belongs to runtime-perf.

Large fixed linear byte/word/Float64 views read directly in split helpers; the
allocation threshold guards the extra specialization so small views use the
shared read helper. All ownership, tracking, storage and bounds checks remain.
Valid floating NaNs return a numeric pair without boxing. Isolated cost: +0.4–1.0%
on crypto/Navier-Stokes/spectral-norm from the larger helper; cumulative results
remain better than the session baseline. Ten focused standalone variants and both
8-case corpus modes pass, including large NaN/-0, offset bounds and detachment.

Numeric Array stores now validate an exact signed index and the live length
before a populated-cell store. Holes, growth, callbacks/frozen state and general
receivers retain fs_numbers_store/fs_set_numeric_index; NaN hole payloads are
normalized as before. Ten standalone variants and both final 10-case corpus
modes pass (threshold 2 encode-checked; independent inf).

Fallback Number construction remains visible to the boxing pass, avoiding the
new_number wrapper in inlining-disabled runtimes. Bowser-config probe, ready
runtime and untimed priming, CPU 28, three interleaved runs of 800k Object stores:
1.828834G → 1.808239G (-1.13%) whole-process instructions. Default/unoptimized
regressions pass; normal CLI matrix is neutral (+0.005%).

## Exact matrix instructions

| Workload | Frozen main G | Session before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9668 | 1.9668 | -0.00% |
| code-load | 5.4686 | 5.6464 | 5.6466 | +0.00% |
| crypto | 1.2421 | 1.1646 | 1.1378 | -2.30% |
| deltablue | 1.4908 | 1.4823 | 1.4823 | +0.00% |
| earley-boyer | 1.1711 | 1.1689 | 1.1689 | -0.00% |
| gbemu | 10.1140 | 9.8150 | 9.6777 | -1.40% |
| mandreel | 66.9875 | 63.4552 | 62.2483 | -1.90% |
| navier-stokes | 2.2450 | 2.1416 | 2.0287 | -5.27% |
| pdfjs | 3.8936 | 3.9915 | 3.9780 | -0.34% |
| raytrace | 1.5762 | 1.5374 | 1.5374 | +0.00% |
| regexp | 4.4444 | 4.4687 | 4.4687 | +0.00% |
| richards | 1.2903 | 1.2228 | 1.2228 | +0.00% |
| splay | 4.2929 | 4.3878 | 4.3877 | -0.00% |
| typescript | 17.6907 | 17.7584 | 17.7578 | -0.00% |
| zlib | 195.4591 | 159.4940 | 150.1380 | -5.87% |
| plb-binarytrees | 0.2485 | 0.2281 | 0.2281 | +0.00% |
| plb-nbody | 0.5071 | 0.4516 | 0.4516 | +0.00% |
| plb-spectral-norm | 0.7600 | 0.3911 | 0.3847 | -1.65% |
| page | 0.2702 | 0.4390 | 0.4390 | -0.00% |
| startup | 0.0372 | 0.0269 | 0.0269 | +0.04% |

Raw profiles: `arrays-before`, `arrays-split1` (discarded prototype), `arrays-split2`, `arrays-typed-index`, `arrays-store-width`, `arrays-split-linear`, `arrays-number-store`.

## Correctness and remaining work

Focused regressions cover numeric/mixed Arrays, holes and prototype getters,
numeric and string keys, exceptional index boundaries, typed stores, BigInt views,
DataViews, strings and arguments objects. Both compiler-option variants pass.
Encode-checked tier 0 threshold 2: 8 cases, zero failures. Independently linked
threshold inf: 8 cases, zero regressions. No Test262 suite/runner was invoked.

An initial misplaced Rust filter ran unrelated ignored diagnostics (including a
Test262 source audit which failed on a missing fixture). It was stopped; the exact
filters after `--` were rerun successfully. These diagnostic failures are not
runtime regressions.

Next: release validation. Release
page/start-up memory and faults, final matrix and Zoo scores remain to measure.
No broader Wasmtime change is proposed; repeated GC reference checks remain.
