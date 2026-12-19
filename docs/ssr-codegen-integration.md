# Preact SSR on the paired Offscript and Wasmtime branches

## Reproducing the build

The reference is Offscript `a830b5f0a` with the Wasmtime fork at
`348ab15e43`. The candidate uses Offscript `aedc91eb4` with Wasmtime
`8effb9f53195cbdd89adb05124f7117d3a5cfbdf`. Both candidate branches are
named `t3/ssr-codegen-integration`. The manifests expect sibling directories
named `offscript` and `wasmtime`. The fork supplies the GC behavior and
weak references required by the host and VM. These are local integration
commits. Publish and pin the paired fork revision before distribution.

From the Offscript checkout, build the host and matching guest with

```sh
scripts/agent-cargo.sh build --features unikernel-vm,http --bin offscript --bin http-bench
(cd crates/unikernel && ../../scripts/agent-cargo.sh build --target x86_64-unknown-none)
```

The ring module and its ABI are unchanged. The VM image format version is
10. The whole-program cache key now includes the Offscript runtime build ID.
Use a fresh cache when switching the sibling Wasmtime checkout independently
of Offscript, since the build ID does not hash external source trees.

## Where the work moved

* **Safepoints and frames.** Cranelift tracks references that may have moved
  along each path, including loop backedges. It sinks eligible root stores
  to cold safepoints, merging up to four values at a join. The conservative
  path still spills at definition. Inline frame reuse requires disjoint
  lifetimes, matching alias regions, no escaping address and full-width
  initialization before a load or stack map. The analysis skips callees with
  more than 64 slots. Stack limits remain in force. Only the Wasmtime
  Cranelift package drops debug assertions in the test profile to avoid
  emitting diagnostic bookkeeping around non-collecting calls.
* **Type checks.** Repeated casts share guarded low-bit checks, module-local
  type metadata and stable heap metadata. Object loads retain their trap
  guards. The compiler combines eligible pairs of constant 32-bit stores
  into one immediate store for fresh x86-64 arrays.
* **Closures and literals.** A captured binding stays local until an escaping
  closure needs the shared scope. The optimization caps the scope at 64 slots,
  eight escape points and 128 total copied slots across sites. The per-module
  pool bounds the static literal globals at 641, with separate flat values
  for the empty string and ASCII characters. Those roots live for the instance.
* **Modules and booleans.** Eligible mutable top-level bindings use globals.
  Live imports see updates and writes to imports still throw. Uninitialized
  and initialized-to-undefined remain distinct. Boolean consumers can use
  an integer condition without a round trip through a boxed value.
* **Property lookup and enumeration.** Watched prototype chains allow cached
  misses. The lazy miss table has 256 triples of integers. Compact shapes
  share ordered keys under an 8,192-entry budget. Mutations invalidate the
  applicable assumptions and unproven cases use the general implementation.
* **String concatenation.** Short appends can reuse an owned narrow buffer
  with up to 64 bytes of capacity. The previous header loses ownership and
  retains its length. Wide strings, ropes and user coercions keep general
  paths. Multi-operand joins still spill across some append calls.

## Correctness

The codec-free runtime previously kept a VM rope encoder after removing its
UTF-8 dependencies. Pruning the optional helper together with its scratch
global lets the linked runtime build. A whole-module fallback previously
masked an eval bug. Both the native compiler and Tier-0 now start a finalizer
with an empty completion and restore the saved completion only after a
normal exit. An empty catch also clears stale Tier-0 values.

`vm serve --whole-program` selects the linked image for statically visible
references to eval or Function in the entry or its imports, including literal
global property accesses. The server reports that choice. Dynamic property
names assembled at runtime can escape this analysis. Use the default split
server for code that relies on dynamic compilation. Standalone whole-module
artifacts and the standalone user-space HTTP server still lack that compiler.

The first integration run passed all 1,049 optimized JS regressions and all
12 selected module tests. After the eval fixes, eight scripts passed in both
compiler modes. The default host and the VM each passed 24 strict, sloppy
and indirect eval cases with Tier-0 enabled and disabled. The host also
matched the existing direct-eval fixture on both paths. The standalone JS
suite guards dynamic compilation, so the linked-runtime checks matter here.

A targeted optimized Test262 selection before the eval fixes preserved all
3,790 previous passes. It passed 4,420 of 4,422 variants, including all 427
previous module compilation failures. Both remaining variants exercised
the same abrupt-finalizer case. Earlier reports marked them unsupported
when batch compilation fell back to standalone compilation. The selection
was not repeated after the fixes.

For both whole and runtime linking, the closure stress case survived 44
full collections with a 2 MiB heap. A 4,000-request Fetch loop checked the
response status, header, HTML prefix and length in each mode at 2 and 16 MiB.
Two concurrent workers in each of the host, whole VM and split VM servers
returned all 24 expected bodies and application headers per server, including
non-ASCII input, both 12-card filters, all 24 cards, fixed text and JSON.
The reference bodies were generated by Node from the same application.

## Measuring the renderer

Install the exact fixture dependencies, then pass the two compiler binaries
to the differential driver on an idle physical core with its SMT sibling idle.

```sh
(cd bench/ssr && npm install --ignore-scripts --no-package-lock)
python3 bench/ssr/renderer.py --cpu 4 "$REFERENCE" target/test262/offscript
```

The [driver](../bench/ssr/renderer.py) extracts the catalog and components
from the [HTTP application](../bench/ssr/app.mjs). It compiles the 1,000-
and 4,000-render programs separately, warms private native caches, checks
the total length and rejects timed cache misses. Each row below is the
median of three paired differences divided by 3,000. The order of the two
binaries alternates. Allocation traffic is the change in occupied plus
reclaimed bytes. It does not measure resident memory.

| Per 12-card render | Reference | Candidate | Change |
| --- | ---: | ---: | ---: |
| User instructions | 1,901,820 | 1,562,438 | −17.8% |
| User cycles | 659,888 | 499,423 | −24.3% |
| GC allocation bytes | 122,192 | 88,920 | −27.2% |
| Run time | 127.0 µs | 95.6 µs | −24.8% |

| Artifact size in bytes | Reference | Candidate | Change |
| --- | ---: | ---: | ---: |
| Minimal Wasm | 1,031,408 | 1,030,583 | −0.08% |
| Application Wasm | 4,664,982 | 4,704,947 | +0.86% |
| HTTP Wasm | 4,306,065 | 4,340,986 | +0.81% |
| Whole VM native image | 23,493,696 | 23,611,552 | +0.50% |

## HTTP results

AMD Ryzen 9 7950X, loopback HTTP/1.1, one worker on CPU 4 or four workers
on CPUs 4–7. Load generation used the same baseline `http-bench` binary
throughout. One client on CPUs 0–1 issued 16 concurrent requests. Three
clients on CPUs 8, 9 and 10 issued 43, 43 and 42 concurrent requests,
respectively, or 22, 21 and 21 for split VM. The split VM therefore has a
different queue depth. Server SMT siblings were kept free of other tests.
The Zoo gate used separate cores 2 and 3. The reference and candidate ran sequentially on the same cores. Older
tables used different client CPUs.

Each server passed byte and header checks before measurement. The routes
were `GET /ssr?category=compute` (3,489 UTF-8 bytes), `GET /fixed` and
`POST /json` (1 KiB). After one second of warmup per route, three 1.8-second
trials measured total requests/s, the highest client p99 per trial, server
user instructions divided by completed requests, and proportional set size
(PSS) sampled under load. Each column reports the median across trials.
Arrows go from reference to candidate. PMU attachment includes the client's
untimed validation requests. PSS covers the server processes and excludes
client and compiler peaks. Fixed and JSON followed SSR in the same workers.

| Workers | Server | Route | Baseline req/s | Candidate req/s | Change | Instructions/req | p99 ms | PSS MiB |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Host | `/ssr` | 6,990 | 8,630 | +23.5% | 2,218,945 → 1,726,516 | 2.87 → 2.37 | 104.5 → 97.8 |
| 1 | Split VM | `/ssr` | 6,720 | 7,960 | +18.4% | 2,198,615 → 1,850,134 | 3.47 → 3.00 | 141.3 → 140.0 |
| 1 | Whole VM | `/ssr` | 7,348 | 9,329 | +27.0% | 1,967,669 → 1,539,170 | 3.24 → 2.70 | 74.0 → 73.6 |
| 4 | Host | `/ssr` | 27,082 | 33,316 | +23.0% | 2,221,941 → 1,730,686 | 8.62 → 7.00 | 151.0 → 152.7 |
| 4 | Split VM | `/ssr` | 26,307 | 30,271 | +15.1% | 2,197,555 → 1,850,546 | 5.31 → 4.10 | 189.1 → 167.9 |
| 4 | Whole VM | `/ssr` | 28,815 | 36,455 | +26.5% | 1,964,446 → 1,535,593 | 8.71 → 6.90 | 109.7 → 100.4 |
| 4 | Split VM | `/fixed` | 199,067 | 207,122 | +4.0% | 143,584 → 135,958 | 0.85 → 0.71 | 197.4 → 188.3 |
| 4 | Whole VM | `/fixed` | 211,471 | 206,465 | -2.4% | 119,326 → 114,265 | 0.99 → 1.03 | 110.0 → 100.0 |
| 4 | Split VM | `/json` | 129,160 | 130,265 | +0.9% | 264,225 → 253,039 | 1.03 → 1.00 | 191.6 → 197.3 |
| 4 | Whole VM | `/json` | 157,915 | 162,874 | +3.1% | 240,248 → 229,076 | 1.39 → 1.39 | 114.0 → 100.9 |

A second whole-VM run reversed the order of the two builds. SSR went
from 29,388 to 36,529 requests/s (+24.3%). Fixed responses went from
213,478 to 214,839 (+0.6%). The fixed-response difference changed sign,
so the evidence supports a repeatable SSR gain and no clear change on
the fixed route. Split VM JSON PSS increased 5.7 MiB in the first run.

Use the [historical four-worker figures](benchmarks.md)
as a rough comparison. The whole VM is at roughly 53% of the recorded Node
26 rate (69,169 requests/s) and 55% of the Bun 1.3 rate (66,096).
The older server and client placements differ. Their peak RSS and these
under-load PSS samples measure different things.

## Integration checks

* The Zoo gate passed all 54 comparisons against `a830b5f0a`. The worst
  score change was −0.77%, maximum compile-time growth was 1.96% and
  maximum Wasm growth in the gate was 0.21%. The gate used 5% score,
  15% compile time and 2% output size limits.
* All 63 VMM library tests and four binary/streaming HTTP tests passed
  after the compiler rebuild and isolation on CPUs 2 and 3. The separately
  timed VM ring test passed on an isolated rerun, as did the HTTP fallback
  matrix and linked module eval test. The ring reported zero remaining
  VMs, pinned pages and table pages after the runs.
* The branch check passes against both the integration base and
  `origin/main`. The default `test262/trunk` comparison reports inherited
  protected paths. The diagnostic list is identical on the unmodified
  integration base. No conformance runner or gate changes are included.

## Remaining work

An independent warm 4,000-render run sampled retired user instructions
on CPU 12 with `OFFSCRIPT_PERF_MAP=1` and `perf record -e instructions:u -c 170003`.
The recursive renderer accounted for 15.1% of candidate samples.
`fs_string_concat_parts_slow` accounted for 12.4%, `fs_string_concat_known`
5.2% and `fs_put_narrow_leaf` 4.0%. Inlining and changed helper boundaries
shift attribution between builds. The next experiment should count which
operand kinds and lengths reach the slow join, then specialize the frequent
combinations while retaining coercion order and immutable aliases.
Even eliminating the entire 12.4% would give at most 1.14× under a
proportional time model. Closing the gap will require improvements in more
than that helper.
