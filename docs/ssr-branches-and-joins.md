# SSR with fewer taken branches and short string joins

The whole-program VM served **50,687 requests/s**, up 24.5% on the
12-product page. All six samples exceeded the previous build's best
result. A separate run with other work on different cores gained 23.8%.
The quiet renderer used 21.1% fewer cycles. Server PSS held steady while
the standalone renderer mapped more file-backed pages.

This round pairs Offscript `4d429c9ed` with the local Wasmtime fork at
`287ad7f2901f8e2ead3fb872bb816230da26fc44`. The reference is Offscript
`01c70e939` (same runtime as `68000348a`) with Wasmtime `8effb9f531`.
The branches are both named `t3/ssr-codegen-integration`. Reproduce the
[paired build](ssr-codegen-integration.md#reproducing-the-build) with
sibling checkouts and separate native caches. The guest ELF was identical
for both builds. All measurements here compare Offscript builds on the
same Ryzen 9 7950X. These are local commits. Distribution still requires
publishing and pinning the matching Wasmtime fork.

## What changed

* **Native branch layout.** A conditional jump to a shared exit can require
  register moves on the edge. Cranelift moves that edge out of line if the
  other successor can fall through. It leaves the target itself in place,
  preserves explicit cold hints, and excludes backedges. No GC or stack
  check was removed. On identical 12-product Wasm, seven alternating
  pairs on CPU 6 measured 389,960 → 350,228 cycles per render (−10.2%).
  Instructions stayed near 1.225 million. A separate counter run measured
  127,873 → 88,026 taken branches (−31.2%) with about 244,409 total
  branches. Mispredictions rose from 101 to 148.
* **[Predicate simplification](predicate-regions.md).** Group string-only
  switch labels by UTF-16 length, share an integer kind across comparisons of
  one saved `typeof` result, and compare eligible lengths directly. A miss
  performs the original operation in place, so earlier effects do not repeat.
  These rewrites saved roughly 34,600 instructions per render in isolation.
  A proposed `Array.isArray` rewrite never matched the emitted sequence
  and was removed.
* **[String assembly](string-fusion-fields.md).** Reuse a short, owned byte
  buffer across delimited fields. Preserve existing prefix views, conversions,
  size checks and the ordinary fallback. The isolated change saved 7.2% of
  cycles and 6,904 allocation bytes per render. Another small record formatter
  used 1.2% more instructions and four extra allocation bytes per record.
* **RegExp lookup.** With a plain local subject, the compiler can combine
  method lookup and character-class testing. The helper checks the receiver
  and prototype shapes, live method key and implementation, original
  `exec`, numeric `lastIndex` and eligible flags before scanning. A miss
  performs the original lookup and call. Effectful arguments and reads
  from captured bindings retain their evaluation order. The 12-product
  profile showed 299 tests per render, 287 on four- or five-word classes.
  Restoring separate lookups at seven sites in a copy of the final Wasm
  raised instructions by about 26,450 per render. Median cycles across seven pairs
  were essentially identical. This is an instruction saving with
  no independent time gain established on the final layout.

The estimates above used different controls and overlap. The following
tables report measured combined results. The compiler uses ordinary
JavaScript operations and runtime types throughout. No framework names,
application constants or assumptions about HTML contents are involved.

## Warm renderer

Run the [renderer driver](../bench/ssr/renderer.py) with the two CLIs,
`--cpu 7 --after-init` and the indicated number of products and pairs.
The driver warms each native cache, checks total UTF-16 length and rejects
compilation during timed execution. For 4 and 12 products, subtract the
1,000-render counters from 4,000 and divide by 3,000. For 96 products use
500 minus 125, divided by 375. Order alternates and each cell is a median.
GC traffic counts occupied plus reclaimed bytes.

| Products | Pairs | User cycles | User instructions | Time (µs) | GC bytes |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 5 | 146,072 → 116,300 (−20.4%) | 459,303 → 410,882 | 27.77 → 22.20 | 30,280 → 27,792 |
| 12 | 9 | 389,480 → 304,977 (−21.7%) | 1,225,305 → 1,083,787 | 73.30 → 57.57 | 81,248 → 74,344 |
| 96 | 5 | 3,131,153 → 2,407,547 (−23.1%) | 9,640,181 → 8,542,118 | 614.13 → 473.07 | 617,552 → 564,280 |

A separate quiet nine-pair repeat on the final CLI measured
387,952 → 305,931 cycles per 12-product render (21.1% fewer).

## Why HTTP needed another change

The first combined whole VM reached 44,429 requests/s against 39,100
(+13.6%) but saved only about 39,000 instructions per request. The HTTP
module constructed a short literal at runtime. That prevented the compiler
from fusing a suffix and its consuming join. The smaller renderer had
already pooled it.

When the compiler sees a literal of 1–32 code units followed by a local
read and a nearby multipart join, it now gives the literal the weight of
a program loop. This affects selection only. The fusion pass still checks
single use and conversion order. Limits remain 512 general literals and
at most 641 static globals. The HTTP build now has both field joins and
the initial reservation. All six renderer modules remained byte-identical
after this change. The first VM run after the change included a cold
server compilation, with up to 145 MiB PSS. Both servers below had
already validated their routes and populated their caches before restart.

## HTTP throughput

Each server processed all six reference responses before timing. Each
server run used one second of warmup followed by three 1.8-second samples of
`GET /ssr?category=compute` on loopback with the reference
`http-bench` client. Four workers used CPUs 4–7 with clients on 8–10.
One worker used CPU 4 with the client on 8–9. Each four-worker whole VM
comparison ran in both orders for six samples per build. Other rows have
three samples per build. Each value is a median. The p99 uses the slowest
client's p99 in each sample. PSS is the server process's proportional set
size during load. Compare within each row because concurrency varies.

| Mode | Workers | Concurrency | Requests/s | User instructions/request | p99 (ms) | PSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole VM, quiet repeat | 4 | 128 | 40,720 → 50,687 (+24.5%) | 1,396,718 → 1,233,662 | 6.08 → 4.86 | 108.1 → 108.1 |
| Whole VM | 4 | 128 | 37,589 → 46,531 (+23.8%) | 1,395,879 → 1,234,214 | 6.65 → 5.40 | 104.0 → 97.6 |
| Whole VM | 1 | 16 | 9,754 → 12,108 (+24.1%) | 1,399,611 → 1,236,134 | 3.18 → 2.59 | 73.8 → 69.7 |
| Host | 4 | 128 | 34,214 → 42,368 (+23.8%) | 1,573,283 → 1,385,190 | 6.84 → 5.41 | 150.3 → 135.7 |
| Split VM | 4 | 64 | 29,544 → 32,963 (+11.6%) | 1,844,805 → 1,837,797 | 4.51 → 4.09 | 180.2 → 180.9 |

The first matrix used dedicated physical cores while correctness and Zoo
checks occupied other cores. The quiet repeat ran after those checks.
The split runtime misses whole-module transforms. It still benefits from
native branch layout. Its instruction count fell by less than 0.4%.

In the quiet repeat, CPU time per request fell from 98.2 to 78.8 µs.
The new rate is 73.3% of the [historical Node throughput](benchmarks.md)
and 76.7% of Bun's. These older runs used different placements.
Matching the historical Node rate at the same worker count would require
roughly 26.7% less service time per request.

## Memory and code size

| Artifact | Reference bytes | Candidate bytes | Change |
| --- | ---: | ---: | ---: |
| Minimal Wasm | 1,030,638 | 1,030,649 | +0.001% |
| 12-product renderer, 4,000 iterations | 3,850,148 | 3,851,098 | +0.025% |
| Whole application Wasm | 4,724,367 | 4,725,115 | +0.016% |
| HTTP Wasm | 4,360,579 | 4,361,392 | +0.019% |
| Whole VM native cache | 23,626,368 | 23,637,024 | +0.045% |

Median peak RSS across seven 4,000-render CLI runs rose from 44.1 to
49.8 MiB on the first cache pair. Five samples of `smaps` 150 ms into each
process showed file-backed native module pages rising from 10.55 to
16.51 MiB. Anonymous RSS was 13.70 → 13.82 MiB. Allocation traffic and
memory residency measure different costs. The quiet repeat with the final CLI
measured 44.4 → 50.9 MiB peak RSS and 13.70 → 13.82 MiB anonymous RSS.
Native file-backed residency was 10.55 → 17.38 MiB.

## Remaining work

Three independent 4,000-render profiles per build sampled user cycles on
CPU 6 at periods of 70,001, 85,009 and 61,043. These are mean exclusive
shares by symbol, including fixed work. Inlining moves some work into the
caller, so compare shares alongside total cycles.

| Symbol group | Reference | Candidate |
| --- | ---: | ---: |
| String assembly | 23.4% | 22.1% |
| Recursive renderer body | 16.4% | 17.9% |
| Object and property helpers | 16.9% | 15.7% |
| Element factories | 6.6% | 7.7% |
| Predicates and comparisons | 10.3% | 6.7% |
| RegExp test helpers | 7.1% | 4.0% |

The next useful experiment would trace the bytes copied and reasons for
failed narrow appends across the remaining string joins. The slow join
alone accounts for 2.2% of samples. Work spread across repeated copies,
classification and short-lived headers has a higher potential ceiling.
These changes specialize small regions with proven or guarded types.
They do not implement general speculative optimization of arbitrary JavaScript.

## Correctness and gates

* All 203 Cranelift codegen tests passed. The two new layout tests cover
  shared exits and loop backedges. The two-edge case remains inline.
* All 182 focused JavaScript cases passed across both compiler modes.
  All 35 selected library tests passed, including Tier 2, VM HTTP fallback
  and literal priority outside the initialization graph.
* The standalone raw-Wasm form of `cast-facts-stress` still differs on
  function source text in both builds. The JavaScript fixture passed with
  whole and runtime links.
* The host and VM passed the 24-case eval completion matrix with Tier 0
  enabled and disabled, alongside direct and indirect eval of the new
  expressions. Standalone HTTP dynamic compilation is unchanged.
* Both link modes produced byte-identical HTML for 4, 12 and 96 products
  and a title containing an ampersand, a less-than sign and a quote. With
  GC verification, 4,000 Fetch requests per mode and heap size passed on
  2 and 16 MiB heaps. Both modes also passed closure compaction and
  2,000 iterations with changing hooks.
* Both builds passed 30 concurrent response checks for each of the three
  server modes, covering compute, storage, all products, Unicode, fixed
  text and JSON. Full bodies, status and the application header matched.
* All 54 Zoo comparisons passed on CPUs 2–3. The first gate had five
  repetitions and the final gate had three. Each of the 19 program and
  driver modules was unchanged by the final pooling adjustment. Final
  scores improved by 0.5–10.9%, fixed-work instructions changed by less
  than 0.01%, the largest compile-time increase was 2.3% and the Wasm
  increase was 11 bytes per workload. Quadrupling the append count
  multiplied instructions by 4.07.
* The branch checks against `01c70e939` and `origin/main` pass. The
  default comparison with `test262/trunk` reports the same protected
  paths as the starting branch. No Test262 or competitor benchmarks ran.
