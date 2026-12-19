# Specializing Preact SSR in the Offscript compiler

The reference for this round is Offscript `d26e44fef`, which already includes
the [earlier integration](ssr-codegen-integration.md). The candidate is
`68000348a`. Both used the same Wasmtime fork at `8effb9f531` and the same
ring VM guest binary. All paired measurements use Offscript on both sides.

The warmed 12-card page took 12.1% less time to render. The whole VM
served 9.0% more requests per second with four workers. Each of the six
candidate trials exceeded the fastest reference trial. The split VM
improved by just 1.1% with a slightly higher p99. Its instruction count
changed by only 0.2%, consistent with most optimizations needing a view
of the whole program. The one-worker whole VM used 2.8 MiB more PSS
under load, even though each render allocated fewer bytes.

## Work removed per 12-card render

| Count after module initialization | Reference | Candidate |
| --- | ---: | ---: |
| Three- through five-part joins | 339 | 214 |
| Of those, general join calls | 279 | 28 |
| Two-part joins going through the slow helper | 324 | 216 |
| String headers allocated | 789 | 697 |
| String byte arrays allocated | 399 | 304 |
| Rope nodes allocated | 111 | 113 |
| Calls to the named-property read helper | 1,168 | 420 |
| Full scalar dispatches | 140 | 13 |
| Calls to the element factory | 127 | 127 |
| Virtual nodes constructed | 139 | 139 |
| Recursive renderer entries | 177 | 177 |

These counts come from separate instrumented Wasm copies, using the same
4,000 minus 1,000 render difference. The timed builds contained no probes.
Compiler transformations can shift work into the caller. A skipped helper
still leaves guards, loads or copies to do.

* [String joins](string-join-flat-pieces.md) eliminate 125 intermediate
  suffix joins and use a short flat copy for eligible views. The former
  owner path still serves 60 joins per render. Combining short tails keeps
  the increase in rope nodes to two.
* [Object reads](shape-specialization-reads.md) check compact layouts and
  load current slots directly. The compiler preserves the original sites
  when live Tier 2 needs to observe their hits. The split runtime keeps its
  existing receiver optimization.
* [Calls and arguments](cross-specialization-arguments.md) use the actual
  count and caller slots until the arguments object escapes. The generated
  product component has eight guarded direct calls to the element factory.
  The dispatch savings match its 127 invocations. A separate small compiler
  probe showed that the fast path for a string predicate on a known
  number skipped both boxing and the runtime type test.

## Build and measurement

Follow the [paired build instructions](ssr-codegen-integration.md#reproducing-the-build).
Use separate caches and a free physical core with its SMT sibling idle. For
the original top-level loop, omit `--after-init`. That option runs the same
work in a Promise callback once module initialization finishes, when the
runtime can reuse settled bindings as it does on HTTP requests.

```sh
(cd bench/ssr && npm install --ignore-scripts --no-package-lock)
python3 bench/ssr/renderer.py --cpu 4 --rounds 5 --after-init "$REFERENCE" target/test262/offscript
```

The [driver](../bench/ssr/renderer.py) checks the total output length and
rejects native compilation during a measured run. Each value is the median
of five paired 4,000 minus 1,000 measurements, divided by 3,000. The order
alternates between the two builds. GC bytes are occupied plus reclaimed
bytes. Resident memory is measured separately during HTTP service.

| 12 cards, CPU 4 | User instructions | User cycles | Run time (µs) | GC bytes |
| --- | ---: | ---: | ---: | ---: |
| After initialization | 1,384,159 → 1,225,304 (-11.5%) | 442,031 → 390,014 (-11.8%) | 84.30 → 74.10 (-12.1%) | 88,840 → 81,248 (-8.5%) |
| Top level | 1,544,148 → 1,385,376 (-10.3%) | 501,637 → 447,851 (-10.7%) | 95.47 → 85.07 (-10.9%) | 88,920 → 81,328 (-8.5%) |

The smaller and larger pages used `--after-init --rounds 3 --cpu 6` with
`--cards 4` or `--cards 96`. The 96-card case uses 125 and 500 renders per
pair to bound total work. Separately, the first full HTML string at each
size was checked against the reference and the total lengths were verified.

| Cards | UTF-16 units | User instructions | GC bytes |
| --- | ---: | ---: | ---: |
| 4 | 1,277 | 514,861 → 459,319 (-10.8%) | 32,752 → 30,280 (-7.5%) |
| 96 | 26,621 | 10,907,881 → 9,640,276 (-11.6%) | 678,904 → 617,552 (-9.0%) |

## HTTP service

The four-worker tests pinned servers to CPUs 4–7 and clients to 8–10.
The one-worker run used CPU 4 and clients on 8–9. Each server validated all
six routes before the load test. After one second of warmup, each trial
measured 1.8 seconds of `GET /ssr?category=compute` with the same client
binary. The four-worker whole VM pair ran in both orders with six trials
per build. Other rows used three trials per build. Each column reports the
median, including the worst client p99 in each trial and server proportional
set size (PSS) sampled during the load. Compare within a row because
concurrency differs.

| Mode | Workers | Concurrency | Requests/s | User instructions/request | p99 (ms) | PSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole VM | 4 | 128 | 35,750 → 38,983 (+9.0%) | 1,536,447 → 1,397,029 | 7.01 → 6.60 | 104.2 → 102.6 |
| Whole VM | 1 | 16 | 9,129 → 10,079 (+10.4%) | 1,538,873 → 1,400,250 | 3.02 → 2.76 | 72.4 → 75.2 |
| Host | 4 | 128 | 33,471 → 35,385 (+5.7%) | 1,730,735 → 1,573,297 | 6.92 → 6.66 | 158.2 → 152.3 |
| Split VM | 4 | 64 | 30,688 → 31,030 (+1.1%) | 1,848,958 → 1,844,502 | 4.48 → 4.60 | 187.1 → 185.2 |

For context, 38,983 requests/s is about 56% of the
[historical Node rate and 59% of the historical Bun rate](benchmarks.md).
The older tests used different placements. Those percentages are approximate.

## Code size and checks

| Artifact | Reference bytes | Candidate bytes | Change |
| --- | ---: | ---: | ---: |
| Minimal Wasm | 1,030,583 | 1,030,638 | +0.005% |
| Whole application Wasm | 4,704,947 | 4,724,367 | +0.413% |
| HTTP Wasm | 4,340,986 | 4,360,579 | +0.451% |
| VM native code cache | 23,611,552 | 23,626,368 | +0.063% |

* Before the final literal-wrapper adjustment, all 1,055 JavaScript scripts
  passed in both compiler modes. The optimized run was completed in two
  batches after the first process stopped. The union of passing script
  names was checked against the full directory.
* On the final build, 38 focused cases and a broader selection of 194
  string-related cases passed across both modes. The two selections overlap.
  All 34 selected library checks passed, including live Tier 2, the VM HTTP
  fallback matrix and linked module eval.
* The default runtime and VM each passed 24 eval cases with Tier 0 enabled
  and again with it disabled. The host also matched the direct-eval fixture
  in both configurations. This work leaves standalone HTTP dynamic
  compilation unchanged.
* The whole VM, split VM and host each served 30 concurrent fixture checks
  per build with six clients. They covered the compute, storage, all and
  Unicode filters, fixed text and JSON. Status, application header and full
  body matched the saved responses.
* With GC verification enabled, a 4,000-request Fetch loop checked status,
  header, prefix and response length at 2 and 16 MiB under both whole and
  runtime linking. Both modes also passed closure compaction and 2,000
  iterations changing prototype hooks and checking captured objects.
* The final Zoo gate passed all 54 comparisons on CPUs 2 and 3, with
  limits of 3% for instructions, 5% for scores, 15% for compile time and
  2% for Wasm growth. Splay had the largest score decline (3.4%) and
  used 1.2% more fixed-work instructions. Maximum compile-time growth
  was 3.3% and maximum Wasm growth in the gate was 0.4%.
* The branch check passes against `d26e44fef` and `origin/main`. Against
  `test262/trunk` it reports exactly the protected-path diagnostics already
  present on the reference. No Test262 runs or competitor measurements
  were made in this round.

## Remaining cost

Three warm 4,000-render runs per build sampled user cycles on CPU 4 with
`OFFSCRIPT_PERF_MAP=1` and `perf record -e cycles:u` at periods of 70,001,
85,009 and 61,043. These are mean shares of exclusive samples by native
symbol. Inlining moves some work into the caller, and individual samples
can land in adjacent code.

| Symbol group | Reference | Candidate |
| --- | ---: | ---: |
| String assembly including the slow join | 32.1% | 22.3% |
| Slow multipart join alone | 12.8% | 1.3% |
| Objects and properties | 16.0% | 17.6% |
| Recursive renderer body | 13.5% | 16.7% |
| Tests and comparisons | 8.1% | 10.8% |
| RegExp test helper | 5.3% | 7.1% |
| Call and arguments helpers | 5.6% | 2.9% |

The large reduction in property helper calls left most object work intact.
The renderer still enters the compact miss helper 238 times, looks up 363
methods and enumerates keys 264 times per render. Some of the successful
reads now appear in the renderer itself. It also runs 299 RegExp tests and
996 literal equality checks, unchanged. The next useful measurements are
which expressions account for those tests and how many of the 139 virtual
nodes can be proven unobservable across callbacks. Eliminating the remaining
slow join alone has little potential. Any attempt to skip creating a node
must account for mutable options, user hooks, reference identity and escape.
