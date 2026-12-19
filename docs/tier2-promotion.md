# How much does broader Tier 2 promotion buy on catalog SSR?

Keep the current selection thresholds. Expanding the set of functions
that ran optimized code from 1 to 25 saved 0.35% of user instructions on
the 12-product page and 0.41% on the 24-product page. It added about
17 MiB of server proportional set size (PSS). A further expansion to 34
functions saved less than 0.7% of instructions on both pages and reduced
throughput on the larger page in all six pairs.

## What actually ran

The default split-module VM compiled 42 units and instrumented 316
functions. The one promoted entry on the synchronous path snapshots
renderer options once per render. Two filters limit coverage.

* Before instrumentation, the compiler counts potential calls back to
  the original module. It excludes functions with at least 6 such calls
  inside loops or at least 12 distinct callees. The recursive renderer
  has 100 loop sites and 48 distinct callees. Its ten direct self calls
  also become table calls when it becomes a candidate. These are static
  counts, including cold paths.
* After warmup, the compiler scores the available feedback and subtracts
  the cost of calls back to the owner. The node constructor has one
  observed property site, a penalty of 12 and a score of zero. The
  element factory has no usable local feedback even when instrumented.
  Its callers have strong evidence. Nine of eleven profiled call sites
  in the card and five of six in the page target that same factory.

Counting serialized batch entries can overstate coverage. A second batch
can replace the first and the guest still has to install the code. A
temporary counter at the start of each optimized body showed 25 distinct
entries executing by turn 512 with wider sampling and relaxed selection.
With empty feedback also allowed, 34 entries executed. These included
86,730 calls to the recursive renderer, 62,230 to the element factory
and 68,110 to the node constructor in the latter run. These counts include
recursive calls and span different installation times. The timed guest
had no execution counters.

| One-worker diagnostic | Current | All useful feedback | Wider sampling | Include empty feedback |
| --- | ---: | ---: | ---: | ---: |
| Instrumented functions | 316 | 316 | 392 | 392 |
| Distinct optimized entries executed | 1 | 21 | 25 | 34 |
| Copied callees in final batch | 0 | 2 | 3 | 3 |
| Specialized property sites across batches | 8 | 29 | 55 | 55 |
| Specialized call sites across batches | 0 | 27 | 39 | 39 |
| Reused receiver checks | 0 | 0 | 0 | 0 |
| Observed source branch hints | 0 | 2 | 2 | 2 |
| Inferred guard hints | 8 | 57 | 97 | 97 |
| Last batch native bytes | 14,056 | 184,464 | 339,496 | 429,384 |

The diagnostics count sites emitted across both compilation waves, so
a site can contribute twice. Native bytes refer to the serialized final
artifact with diagnostic counters. The widest run used about 65 ms
and 136 ms for its two background compiles, compared with one 6 ms
compile for the default policy. These are single-run observations.

The final nine promotions added 89,888 native bytes and no new specialized
sites. A specialized call can still dispatch through a table. In the
card, intervening calls prevent the compiler reusing a receiver check
across the eight specialized property reads. A separate two-pair control
expanded the instrumentation alone and retained the current score
threshold. Only the options snapshot ran in Tier 2. Instructions rose
0.33% and 0.32% for the two pages.

## Paired VM measurements

The reference was Offscript `461f56e9c` with Wasmtime `abf85de3e`.
The experimental host included the wide-call correction described below
in every timed policy in the two six-block comparisons. The guest used
the reference build. The harness varied compile-time selection, never
supplying a profile, function name or call target. All policies collected
their own feedback from ordinary requests.

Each block ran six policies in a balanced order. Each policy appeared
once in each position over six blocks. The first two columns of changes
show the median within-block change in user instructions per request.
Throughput is the median within-block change in requests per second.
PSS is the paired change in MiB at 24 products. Entries come from separate
one-worker execution checks.

| Policy | Entries | Instructions, 12 | Instructions, 24 | Throughput, 12 | Throughput, 24 | PSS, 24 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Admit callers with at least three profiled calls | 3 | −0.37% | −0.43% | +0.48% | +0.96% | +1.6 |
| Raise callee copy limit from 80 to 600 IR instructions | 3 | −0.47% | −0.54% | −0.66% | −1.58% | +4.0 |
| Larger copies plus hot callers and wide entries | 5 | −0.58% | −0.66% | −0.99% | −0.89% | +3.3 |
| Admit all hot functions with useful feedback | 21 | −0.56% | −0.63% | +0.24% | +0.96% | +5.2 |
| Also relax static size and owner-call limits | 25 | −0.35% | −0.41% | +0.58% | +0.51% | +16.8 |

The current policy served a median 64,001 and 38,573 requests/s in
this comparison. Each policy had both faster and slower runs on each
route. The larger copy limit made the 581-instruction factory available
at 13 compatible call sites. It left the six-argument call on the wide
table. Both the copy-only experiment and the caller-only experiment
promoted the same three entries.

A second comparison ran every ordering of the current policy, wider
sampling and wider sampling including hot functions without usable
feedback. The 34-entry policy changed instructions by −0.60% and −0.67%,
throughput by +0.88% and −4.41%, and PSS by +18.3 and +17.6 MiB. The
12-product throughput range was −12.44% to +3.28%. On 24 products it was
−5.76% to −0.83%. Host load varied, and the small throughput changes
did not repeat consistently across comparisons.

Both comparisons used [the catalog app](../bench/ssr/app.mjs), a fresh
four-worker ring VM on CPUs 12–15 per run and 128 connections across
clients on CPUs 7, 10 and 11. Other builds and tests used separate cores.
Each run warmed for 1.75 s. Routes alternated order between blocks with
a further 0.35 s warmup and 1.25 s measured per route. The two comparisons
completed 6,810,918 timed requests with zero reported errors or resets.
Separate byte comparisons covered six fixtures before and after load,
including both HTML pages at 3,489 and 6,705 bytes. PSS covers the server
process, including code and VM memory, and excludes clients and builds.

## Correctness and next experiment

Increasing the copy limit exposed a wide-to-scalar dispatch bug. A
six-argument call lost the final two arguments and shortened the smaller
page to 2,223 bytes. [Tier 2](../src/tier2.rs) now preserves the wide
table adapter whenever the available batch entry or copy is narrow.
It also clears live cached property arrays on a read miss. A getter on
another receiver can delete or redefine a property and shift its slot.
The fast path keeps the cached arrays when its guards succeed.

The [regression](../tests/js/live-tier2-promotion.js) covers a copied
callee, a co-promoted callee and a getter that changes a different
receiver. The host test waits for the actual table swaps, then checks a
fresh request. Before the fixes, both rest arguments became undefined
and the getter case returned 4 instead of 9.

With the experimental selection code and execution counters removed,
four order-balanced pairs compared the fixes in `4b43735aa` with
`461f56e9c`. Across 1,035,059 more timed requests, the median paired
instruction changes were +0.004% and +0.047%. The fixed build served
64,252 and 39,066 requests/s, with paired changes of −0.68% and −0.08%.
Both ranges crossed zero. Server PSS changed by −1.9 and −1.7 MiB.
All 15 targeted Tier 2 tests and 76 related JavaScript cases across
the two compiler modes passed.

A useful next experiment is to keep recursive calls direct within a
version of a function, then measure the cost of dispatch and calls back
to the owner separately. Instrument only the external entries in one
control and collect dynamic counts for owner calls on a separate run.
The static filter counts cold loop bodies and warm paths equally. The
present data do not establish how much time those calls cost. Any change
must retain the existing fallback and invalidation behavior.
