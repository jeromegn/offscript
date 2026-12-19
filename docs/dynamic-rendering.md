# Reducing the cost of dynamic rendering

This follow-up to the [paired compiler and runtime measurements](ssr-codegen-results.md)
uses the same [application](../bench/ssr/app.mjs). Each request still builds
the component tree and renders a new response. The compiler matches
JavaScript operations independently of package names, components and routes.

On the 12-product page the linked VM reached 62,252 requests/s (+1.0%)
and the whole-program VM reached 73,842 (+0.3%). The clearest improvement
was 8.6% less GC allocation per render in both modes.

## Which operations change

* When testing whether a named property is callable, an array with no
  named properties can use a negative lookup on its current prototype
  chain. This excludes `length` and potential indices. Own properties,
  accessors, proxies and uncertain chains take the normal lookup path.
* In whole-program code, up to six consecutive optional callback checks
  can share the receiver check. A hit requires every field to be an own
  data property containing `undefined`. One miss restarts the original
  sequence at the first check. An earlier callback or getter can therefore
  replace a later callback.
* An eagerly compiled ES module of at least 64 KiB can inline small
  private helpers for predicates, call guards and indexed access. Imported
  functions remain calls. The pass visits large callers before recording
  source offsets, scans up to 512 KiB of caller bodies and spends at most
  the smaller of 24 KiB and 1/67 of the input unit on expansion. Each
  caller can add up to 256 locals. Lazy compilation, eval and Tier 0 keep
  their existing paths. The server can apply this optimization after
  Tier 2 has recorded its templates. See the [inlining limits](large-caller-inlining.md).
* When short ASCII prefixes stay private across conditional field appends,
  the last byte of an existing 64-byte buffer stores the length. This
  avoids allocating a string header for each discarded intermediate result.
  An ordinary read materializes a string. The final join can use the
  entire buffer. Before reusing storage the compiler checks both arms of
  each assignment and verifies the temporary use counts. It accepts at
  most four assignments and 16 reads between initialization and use.
  An additional use of a result temporary rules out the optimization.
  The fallback keeps earlier text intact if user conversion code throws.
  No prefix cache or new long-lived root is required.

## How to interpret the measurements

Offscript `95411ef96` is the reference and `0bd34c429` is the candidate.
Both use Wasmtime `80a27fa2cd`. Server results include routing, application
code, encoding and transport. Isolated render results include filtering
the products and building the HTML string. They exclude HTTP handling.
GC bytes measure allocation traffic. PSS measures resident memory,
dividing shared pages among the processes that map them.

## Dynamic HTTP results

Four workers ran on CPUs 12–15 of a Ryzen 9 7950X. Three clients on
CPUs 6–7, 8–9 and 10–11 held 43, 43 and 42 concurrent connections.
Each link mode ran the reference, candidate, candidate and reference in
that order, restarting the server each time with a warm code cache.
Each route had two seconds of warmup and three two-second measurements
per start. Values are medians of six intervals. Each interval sums
client throughput and uses the highest client p99. The 12-product
`compute` route returns 3,489 bytes and the 24-product `all` route
returns 6,705 bytes.

| VM | Products | Requests/s | Change | p99 ms | User instructions/request | PSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| Linked | 12 | 61,625 → 62,252 | +1.0% | 4.000 → 3.962 | 982,379 → 979,412 | 175.4 → 161.3 |
| Linked | 24 | 36,900 → 37,265 | +1.0% | 6.776 → 6.696 | 1,746,390 → 1,737,686 | 191.7 → 181.6 |
| Whole-program | 12 | 73,639 → 73,842 | +0.3% | 3.302 → 3.326 | 817,327 → 812,305 | 101.8 → 102.9 |
| Whole-program | 24 | 45,416 → 45,800 | +0.8% | 5.458 → 5.362 | 1,443,979 → 1,432,585 | 117.6 → 115.2 |

The clients completed 5,238,251 timed requests. Error and reset
counters stayed at zero. Each launch checked status, the application
header and exact response bytes for fixed text, compute, storage, all,
a Unicode query and JSON before and after load. The timed clients check
success. The earlier trial during concurrent compilation was discarded.
The linked 12-product samples ranged from
61,094 to 61,898 requests/s for the reference and
59,577 to 62,622 for the candidate.
The whole-program 12-product samples ranged from
72,678 to 73,976 requests/s for the reference and
72,984 to 74,456 for the candidate. The ranges overlap in both modes,
so these medians give limited evidence of a repeatable throughput gain.

## Isolated renderer

The loop applies the same product filter and stock calculation and
includes the doctype. Each run verifies the aggregate string length.
The candidate saves about 6,216 bytes of GC allocation per render
in each linking mode.
The table gives the median of eight alternating pairs on CPU 5. Each
pair subtracts the 2,000-render run from the 16,000-render run and divides
by 14,000. The server and clients ran on separate physical cores.

| Mode | µs/render | Instructions/render | GC bytes/render | GC change |
|---|---:|---:|---:|---:|
| Linked | 42.81 → 42.34 | 815,863 → 809,511 | 72,203 → 65,987 | −8.6% |
| Whole-program | 36.47 → 35.22 | 724,367 → 713,500 | 72,176 → 65,960 | −8.6% |

## Remaining costs

A separate CPU 4 profile took a sample every 65,537 user cycles. The
window runs from 40 ms after the first sample in the recursive renderer
until 40 ms before its last sample. The columns are exclusive sample
shares. Inlining can move work from a helper into its caller.

| Mode | Recursive renderer | Concatenation and rope helpers | Scalar dispatch, unit helpers and local target guards |
|---|---:|---:|---:|
| Linked | 29.6% → 32.5% | 15.0% → 12.3% | 7.3% → 7.3% |
| Whole-program | 31.7% → 29.9% | 12.4% → 11.2% | 0.7% → 0.7% |

The largest remaining block is the generated recursive renderer. Even
eliminating the measured scalar and unit helpers would leave most of
the linked rendering cost. The next experiment should measure work
inside the caller, including repeated receiver validation and the
lifetime of temporary objects across recursive calls.

The four linked unit files cached by the two standalone workloads grew
from 359,266 to 363,646 Wasm bytes and from 1,178,720 to 1,187,160
native bytes. These totals include both loop drivers and exclude the
shared runtime. The linked HTTP runtime image grew by 6,024 bytes.
The whole-program HTTP image grew by 1,568 bytes. PSS includes mapped
code and varies with residency. These short runs do not establish a
long-term memory bound.

## Correctness and performance checks

The [array tests](../tests/js/array-callable-guards.js) change the
prototype, add and remove own properties and check receiver identity
through accessors and proxies. The [callback tests](../tests/js/own-callback-groups.js)
check that the first callback or getter can change the next read.
The [field tests](../tests/js/string-fusion-fields.js) retain earlier
prefixes, trigger an exception during coercion and check narrow and
wide text at the buffer boundary. The compiler tests also inspect
the transformed operations and execute a helper with an imported fallback.

Additional checks compared the HTML with saved output in both link modes,
ran 4,000 renders on 2 MiB and 16 MiB heaps with GC verification, and
exercised direct eval in the default runtime and VM with Tier 0 enabled
and disabled. A separate 1,680-case test combined live imports, callback
changes, observed prefixes and Unicode strings. A large ES module also
checked live binding replacement, proxy calls, getters and exception stacks.

The Zoo gate passed on CPUs 2–3. Fixed-work instruction counts changed
by less than 0.1% on all six workloads. The largest score drop was 3.3%
on Navier–Stokes. The largest compile-time increase was 6.1% on
DeltaBlue. Each output grew by 67 bytes. Quadrupling the number of
string appends took 4.00 times as many instructions on both builds.

The default and unoptimized JavaScript regressions passed all 2,190
cases. Rust results were 1,039 library tests, the separate SPSC benchmark,
26 module tests, 600 engine tests, 64 HTTP tests and 45 CLI tests passed.
The runners reported 71 ignored tests. This round did not run Test262.
