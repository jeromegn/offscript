# CatalogPage performance with the paired compiler and runtime

The default linked VM delivered **61,601 requests/s**
(+77.2%) and the whole-program VM
delivered **73,809 requests/s** (+46.7%).
The whole-program median was 6.7% above the
[archived Node 26.13 result](benchmarks.md#1-http-server--real-web-applications)
of 69,169 requests/s. The default linked VM was 10.9% below it.
Only Offscript ran here. The archived copy returned
3,487 bytes and the [current app](../bench/ssr/app.mjs) returns 3,489.
The comparison between the two Offscript builds uses identical inputs.

## Four workers, 128 concurrent requests

The starting pair was Offscript `0372c55ae` and Wasmtime `287ad7f290`.
The final pair was Offscript `024cfa393` and Wasmtime `80a27fa2cd`,
both on `t3/ssr-codegen-integration`. The [app dependencies](../bench/ssr/package.json)
are Hono 4.13.24, Zod 3.25.76, Preact 10.29.8 and preact-render-to-string
6.8.3. The compiler optimizations apply to
ordinary JavaScript. No package names or application functions select them.

The table shows medians over six warm trials per build on a Ryzen 9 7950X.
PSS is proportional resident memory of the server sampled during each trial.
Lower p99 and instruction counts are better.

| Server | Requests/s | Change | p99 ms | Instructions/request | PSS MiB |
|---|---:|---:|---:|---:|---:|
| Default linked VM | 34,772 → 61,601 | +77.2% | 7.177 → 3.986 | 1,834,008 → 982,742 | 204.2 → 179.5 |
| Whole-program VM | 50,328 → 73,809 | +46.7% | 4.921 → 3.281 | 1,233,700 → 817,209 | 106.9 → 103.9 |
| Host | 43,630 → 64,118 | +47.0% | 5.290 → 3.546 | 1,385,025 → 925,363 | 159.5 → 156.4 |

The whole-program range was 73,175–74,166 requests/s. The
linked VM range was 61,190–62,068. Each server ran on CPUs
12–15. Three `http-bench` clients on 6–7, 8–9 and 10–11 used 43, 43 and
42 concurrent connections to `/ssr?category=compute`. The order was
baseline, candidate, candidate, baseline. Each start had two seconds of
warmup followed by three trials of three seconds each. Each trial sums client rates
and takes the largest client p99. Process user instructions include the
small amount of untimed client setup traffic. The servers used separate
native caches. All six routes passed status, application header and exact
body checks before timing.

Both sides started with populated native caches in the table. In a
separate first launch of the final build with an empty cache, the three
intervals gave a median PSS of 153.3 MiB in the whole VM, 188.8 MiB in
the linked VM and 158.3 MiB on the host. Restarting with those caches
gave 102.2, 178.3 and 156.4 MiB respectively. This measures server
residency after compilation and warmup, excluding the compilation peak.

## Isolated rendering

The renderer excludes HTTP, input filtering, startup and native compilation.
It runs after module initialization. Each measurement subtracts the smaller
run from the larger run with a hot code cache on CPU 7, then divides by the
additional renders. There were nine alternating pairs for 12 products and
seven for 4 and 96 products. The small and large counts were 1,000 and
4,000 for the two smaller pages and 125 and 500 for the largest page.

| Products | Instructions | Cycles | Cycle change | Time µs | GC allocation bytes |
|---:|---:|---:|---:|---:|---:|
| 4 | 410,898 → 257,711 | 117,056 → 66,974 | −42.8% | 22.1 → 12.7 | 27,792 → 26,752 |
| 12 | 1,083,792 → 679,680 | 307,783 → 174,130 | −43.4% | 58.0 → 33.0 | 74,344 → 71,752 |
| 96 | 8,542,065 → 5,201,144 | 2,353,053 → 1,326,285 | −43.6% | 448.3 → 254.7 | 564,280 → 544,184 |

For the 4,000-render workload, Wasm size changed from 3,851,098 to
3,900,101 bytes (+1.3%). GC allocation traffic measures bytes occupied
and reclaimed during the run. Resident memory is measured separately.

## Regression checks on the final pair

The six Zoo workloads used 2.1–5.4% fewer instructions. Scores rose
0.4–9.0%, Wasm size grew 0.5–0.7% and compile time changed by
−1.0% to +2.8% including the minimal module. A first inlining limit
had penalized indirectly called loops. Restoring their original inlining
budget brought the affected workload back within the gate.

Across the final verification runs, 1,038 library checks passed, along with
2,186 JavaScript cases across two compiler modes, 600 engine cases,
64 HTTP cases, 26 module cases and 45 CLI cases. The SPSC test ran
separately on two physical cores.
The JavaScript and integration suites used `cde929f1e`. A concurrent
VM build was disabling the process-wide WAT diagnostic used by a
typed-array allocation test. After `024cfa393` left that preference to
the host, the complete library rerun passed. The CLI already selects
binary-only output for VM invocations. The final measurements, eval and
GC stress checks use the rebuilt CLI and guest.

The library and integration targets marked 71 cases ignored. Cranelift
passed 207 tests. Test262 and competing runtimes were excluded from this run.
The default runtime and VM passed the eval checks with and without
`--no-eval-tier0`. The linked and whole builds each rendered 4,000 pages
at each of 2 and 16 MiB of GC heap under GC verification. The standalone
HTTP server still has no dynamic compiler.

## Additional measurements during development

The response-size, cold-start, heap-pressure and sustained-load measurements
below used Offscript `9a099bed6` and Wasmtime `ecf5ed80d1`, before the final
correctness fixes and the adjustment to loop inlining. The 128-connection workload
reached 62,743 requests/s in the linked VM and 71,818 in the whole VM.

### Varying the response size

A separate run on CPUs 4–7 used the same four VM workers. The linked VM
had 64 concurrent requests and the whole VM had 128. Each cell is the
median of six intervals. Compare each row against its own baseline.

| Server | Page | Body bytes | Requests/s | Change | p99 ms |
|---|---|---:|---:|---:|---:|
| Linked | Unicode query, no matches | 205 | 131,802 → 159,296 | +20.9% | 0.98 → 0.76 |
| Linked | Compute, 12 products | 3,489 | 34,554 → 61,017 | +76.6% | 3.77 → 2.16 |
| Linked | All 24 products | 6,705 | 20,045 → 37,734 | +88.2% | 7.69 → 3.58 |
| Whole | Unicode query, no matches | 205 | 172,856 → 196,230 | +13.5% | 1.28 → 1.22 |
| Whole | Compute, 12 products | 3,489 | 49,952 → 71,310 | +42.8% | 4.82 → 3.46 |
| Whole | All 24 products | 6,705 | 29,798 → 44,820 | +50.4% | 8.34 → 5.54 |

### Cold starts and memory

Four alternating pairs on CPU 3 ran 4,000 renders from a new cache and
then from a new process using that cache. Cold elapsed time includes
startup, compilation, cache writes and rendering. Whole-program input
was already Wasm. Linked input was the source module graph. The standalone
measurements include native code, compiler allocations and process startup
as applicable. Server measurements above exclude compilation.

| Input | Cold time s | Cold peak RSS MiB | Warm time ms | Warm peak RSS MiB |
|---|---:|---:|---:|---:|
| Whole Wasm | 8.800 → 7.720 | 297.5 → 287 | 244.5 → 153 | 50 → 42 |
| Linked source | 9.872 → 9.250 | 323 → 315.5 | 373.5 → 183 | 51 → 45 |

The sampled warm anonymous memory changed by less than 0.3 MiB for
either input. Much of the peak improvement came from reduced
[file-backed residency](native-cache-residency.md). For the four-worker
whole VM, a separate first-start check sampled 153.2 → 151.8 MiB PSS
after the same route sequence. Starting with a populated cache gave
107.3 → 102.5 MiB.

On a 2 MiB heap, five warmed runs of 4,000 renders gave a linked renderer
average of 93.9 → 46.4 µs per page and whole-program average of 60.7 → 36.7 µs
(medians of run averages, including setup). Full collections per run fell
from 17 to 13 and 14 to 13 respectively. Both candidates used roughly
1.5 MiB of resident GC storage. The same workloads on the default 16 MiB
heap took 43.2 and 34.4 µs per page with no full collections.

A separate four-worker run alternated the 12-product route, all 24 products
and the original route for 69 seconds of load per mode. Both servers reported
zero errors, full collections and fallback resets. PSS increased with the
larger working set. These short runs cannot establish a long-term bound.

| Server | Requests | Minor GCs | PSS after 12 products | After 24 | After returning to 12 | Idle |
|---|---:|---:|---:|---:|---:|---:|
| Linked, c=64 | 3,701,611 | 73,304 | 175.7 MiB | 183.7 MiB | 184.2 MiB | 184.0 MiB |
| Whole, c=128 | 4,290,856 | 85,376 | 106.3 MiB | 120.9 MiB | 123.3 MiB | 122.1 MiB |

## Sources of the gains

The experiments below isolate changes at different points in development.
Their effects overlap.

* [Fusing string fields](string-fusion-fields.md) moved the linked renderer
  from 1,614,676 to 1,410,549 instructions and from 88,843 to 75,299
  allocated bytes per render. The compiler preserves conversion order.
  Short joins share one backing array without changing an earlier prefix.
* [Stable imports](linked-module-reads.md) removed a further 10.5% of
  linked rendering instructions in a separate experiment. Mutable imports,
  cyclic initialization and scope changes still need the general path.
* [Guarded calls](linked-call-specialization.md) and [object copies](linked-object-copies.md)
  now survive live specialization in the VM. With the same feedback sites,
  user instructions fell from 1,152,331 to 1,030,304 per HTTP request.
* The Wasmtime fork emits shorter x86-64 branches and stack references,
  packs eligible four-byte slots and reuses cheap constants. The reserved
  null header lets the compiler share more GC type checks. A separate
  hardware-counter run on the paired builds measured 76,523 → 46,633
  taken branches and 30,629 → 19,640 instruction cache fills from L2 per
  render. The counts include the effects of both compilers.
* [VM response lifetime](vm-response-lifetime.md) matters under pressure.
  Retaining a batch through collection kept its string tree alive. Releasing
  it reduced guest pages from 146.1 to 76.2 MiB in a separate single-CPU
  pressure experiment. The VM can now retry delivery of an owned response
  without running the handler again.

## Other workloads and limits

A one-worker run on CPU 3 with one request at a time reduced median
latency from 166 to 115 µs in the linked VM, 120 to 95 µs in the whole VM
and 127 to 98 µs on the host. These were six warm intervals per build.
The same changes improved four-worker JSON throughput by 7% in both VMs
and 13% on the host. Fixed responses changed by less than 1% in both VMs.
On the host the fixed route fell from 205,960 to 199,557 requests/s and
p99 rose from 3.11 to 3.95 ms. These additional runs used the same
runtime sources before the regression fixture and documentation were added.
The low-concurrency run overlapped a build on disjoint CPUs.

A repeat with the development CLI and reversed order confirmed the fixed-route
slowdown at concurrency 128. Throughput fell from 205,823 to 201,531
requests/s, with p99 increasing from 3.25 to 3.82 ms. Instructions per
request fell from 131,742 to 111,856. At concurrency 32, throughput fell
3.3% and p99 rose from 0.77 to 1.87 ms. The cause remains unresolved.
JSON throughput rose from 150,763 to 166,130 requests/s on the repeat.

For larger responses, the [mixed-width VM encoder](vm-mixed-ropes.md)
avoids an intermediate UTF-16 copy and retains up to 192 KiB more per worker.
In an isolated test of completed 1 MiB buffers at concurrency 16, throughput
rose from 2,740 to 4,166 requests/s and p99 rose from 6.599 to 6.698 ms.
The [partial encoder measurements](text-encoder-stage.md) include regressions.
Repeated `éñøj` in one direct loop used 31.4% more cycles, and the linear
memory control used 5.9% more. The HTTP loop improved on the same dense text.

## Remaining costs

In a separate 80,000-render CPU profile, the recursive renderer accounted
for 28.6% of samples when linked and 25.8% when built whole. Field joins
took 6.7% and 7.4% respectively. The renderer includes inlined helpers.
Inlining changes where samples are attributed.

A trace of generated x86-64 code for a 12-product render counted 4,591
function entries, down from 11,678. It still executed about 111,000 explicit
stack accesses plus 39,100 pushes and pops. In the recursive renderer
alone, loads from the two busiest frame offsets accounted for 24,014
instructions. The next high-value experiment is to shorten the lifetime
of values across recursive calls and specialize common argument shapes
under guards. Merely eliminating those two loads everywhere they occur
in this function would remove only 3.6% of traced instructions. Any larger
gain needs to remove repeated work across calls while preserving user
hooks, property mutation, exceptions and moving GC.

## Reproduction

Use sibling checkouts named `offscript` and `wasmtime` and the starting
and final pairs listed in the four-worker section. The local workspace
overrides the git dependency with that sibling.
Build the CLI and guest together. The VM cache format is version 11 and
the engine serialization changed. Use separate cache directories for the
two builds. Earlier native artifacts need recompilation. A mismatched
guest and CLI rejected the image in the version check. The kernel module
was unchanged.

From Offscript, with the dependencies in `bench/ssr/node_modules` installed,
build each pair and save its executable and guest before switching.

```sh
scripts/agent-cargo.sh build --features unikernel-vm,http --bin offscript --bin http-bench
(cd crates/unikernel && ../../scripts/agent-cargo.sh build --target x86_64-unknown-none)
```

Use the [renderer script](../bench/ssr/renderer.py) to reproduce the fixed-work
measurement with saved executable paths. Set `--rounds 7` for 4 and 96 cards.

```sh
python3 bench/ssr/renderer.py --cpu 7 --rounds 9 --after-init --cards 12 "$before" "$after"
```

Serve `bench/ssr/app.mjs` with four workers using `vm serve` for the default
linked VM, `vm serve --whole-program` for the whole VM or `serve` for the
host. Set `OFFSCRIPT_UNIKERNEL_BACKEND=ring` for the VM, give each build
its own `OFFSCRIPT_CACHE_DIR`, and set `OFFSCRIPT_UNIKERNEL_ELF` to the
matching guest. Use the CPU placement, route, warmup and concurrency above.
