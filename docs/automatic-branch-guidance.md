# Automatic branch guidance for live Tier 2

A server learns from its first requests. When a hot function is worth
specializing, the background compiler can put infrequent paths after its hot
code. This needs no recorded traces, offline training run or application
annotations. Both sides of every branch remain executable.

Use `offscript serve app.mjs` or the default linked `offscript vm serve app.mjs`.
The host CLI now compiles server source inside the same Tier 2 scope as
the prepared HTTP API. Loading precompiled Wasm does not retrofit probes.
One-shot `compile` and `run` stay outside this scope. The VM's optional
`--whole-program` mode retains its existing opt-in tiering policy.
`OFFSCRIPT_LIVE_TIER2=0` disables live tiering for a new compilation.

## What the compiler observes

* The [Tier 1 pass](../src/tier2/branch_profile.rs) picks up to eight
  substantial `if` sites in source IR order per candidate. At least one arm
  must have eight top-level instructions. It skips loops, catch bodies and
  internal inline-cache blocks. In split modules, probes are reserved for
  functions whose property accesses could independently justify promotion.
  Functions with dynamic call feedback or calls back to the owner inside a
  loop skip the probes. These functions can still benefit from the layout of
  specialized guards.
* A function's entry heat check also decides whether to sample this invocation.
  During the first 64 calls by default, each visited site increments one of
  two 32-bit counters. The condition is evaluated once and retains its original
  value. The counter update needs no host call, heap allocation or per-request
  buffer. The maximum reservation is 64 bytes per candidate, or 4 KiB per
  unit with 64 candidates. The counters live as long as the owner module.
* Counters travel at the end of the existing call feedback window. At the turn
  boundary the host keeps a direction only after at least 16 observations
  with at least 95% agreement. The artifact cache key includes those directions.
  Counts with the same direction share code. Opposite directions receive
  different cache entries. The VM cache format advances to 12 so cached
  code and the new window layout stay together.
* Branch feedback only guides functions already selected for Tier 2.
  It cannot independently trigger a compilation. Tier 1 stops updating the
  counters at the heat threshold. A function that stays in Tier 1 still
  checks the sampling flag at each instrumented site. A promoted body has
  no probes. A later change in traffic can make a layout less useful, since
  there is no periodic retraining for branch direction alone. If a prototype
  change invalidates the specialization, a fresh heat window clears the old
  counters before collecting new observations.

## How layout changes

The [specializer](../src/tier2.rs) marks observed branches on the original
template before rewriting calls and property accesses. It separately marks
the shared failure block of generated guards for specialized property and
call sites as cold. A guard miss is inferred from inline-cache feedback.
It is not a direct branch count. The existing shape, epoch, identity and
call-target checks still branch to their full fallback on a mismatch.

The [encoder](../src/tier2/branch_hints.rs) resolves offsets in the finished
module, including each function's local declarations. It replaces each
marker with seven single-byte Wasm NOPs to preserve call-site offsets. The
standard `metadata.code.branch_hint` section precedes the code and supersedes
optional static hints on that module. Wasmtime emits no machine instructions
for those NOPs. Only a hinted background compile needs a configuration with
branch hinting enabled. The initial engine keeps its pretranslation cache.

The VM exposes `/__offscript/metrics`. For the host CLI, set
`OFFSCRIPT_METRICS=1` to enable this diagnostic endpoint on a trusted listener.
Its `tier2` counters are process-wide. `branch_hints` counts source directions
and `guard_hints` counts inferred guard misses in generated modules.
`specialized_installs` counts successful installs. A shared artifact may be
installed on multiple workers, so these counters need not increase together.

## Checking that traffic changes layout

Run [the quote workload](../bench/tier2/branch-feedback.mjs) on a fresh server.
For a host build with the `http` feature, use

```sh
OFFSCRIPT_METRICS=1 offscript serve bench/tier2/branch-feedback.mjs --workers 1 --listen 127.0.0.1:3000
```

With the matching guest, `offscript vm serve` accepts the same source and
worker count. Each response computes 4,096 quotes from two object layouts.
The item fields are read before the conditional, keeping property sites
fixed. Start with repeated requests to one route until
`tier2.specialized_installs` increases. Then switch to the other routes.
Repeat with a fresh process for each initial route.

| Initial traffic | Expected body | Observed branch hints | Inferred guard hints |
| --- | ---: | ---: | ---: |
| `/fast` | 184320 | 4 | 8 |
| `/slow` | 147456 | 4 | 8 |
| `/mixed` | 165888 | 3 | 8 |

The mixed route alternates the two outcomes. The other three conditionals
test optional fields that are absent in all three runs. These counts are
observations for this build, not a promise of the API.

On a Ryzen 9 7950X, four order-balanced blocks used a fresh single-worker VM
per traffic pattern. After promotion, each measurement took 512 responses
per route. For `/fast`, the median retired user-mode branches per quote went
from 210.72 with mixed warm-up to 209.73 with matching warm-up. For `/slow`,
the corresponding counts were 207.72 and 206.72. Reversing the learned
direction gave the same result bodies. Median guest time per quote moved
from 40.00 to 39.84 ns for `/fast` and from 38.96 to 39.06 ns for `/slow`.
The change in layout is measurable. The timing results do not establish
a consistent throughput gain.

## Linked VM measurements

The 19 December 2026 comparison used the [catalog app](../bench/ssr/app.mjs)
on a Ryzen 9 7950X. The baseline paired Offscript `ee17c6035` with Wasmtime
`80a27fa2cd`. The second build kept Offscript unchanged and used the sibling
Wasmtime fork at `abf85de3e5`. This revision keeps imported call targets and
callee contexts read-only while allowing their loads to stay near the calls
that need them. The third build adds Offscript `da1f2a28a` with automatic guidance.
Both repositories use `t3/ssr-codegen-integration`.

Six blocks covered every order of the three builds. Each run started a fresh
four-worker VM on CPUs 12–15 with a build-specific warm cache. Three clients
on CPUs 7, 10 and 11 shared 128 connections. After 1.75 seconds of warm-up,
the two routes alternated order between blocks. Each route had a further
0.35 seconds of warm-up and 1.25 seconds of measurement. All 2,289,533 timed
requests completed without errors or resets. Separate fixture checks covered
six routes, including both HTML responses at 3,489 and 6,705 bytes.

| Metric | Baseline | Delayed loads | Both | Adding guidance | Both vs baseline |
| --- | ---: | ---: | ---: | ---: | ---: |
| 12 products, requests/s | 62,154 | 64,307 | 63,851 | −0.74% | +3.00% |
| 12 products, CPU µs/request | 64.33 | 62.19 | 62.62 | +0.72% | −2.91% |
| 12 products, user instructions/request | 981,843 | 970,267 | 964,855 | −0.55% | −1.73% |
| 12 products, process PSS (MiB) | 186.40 | 184.86 | 184.65 | −0.08% | −0.97% |
| 24 products, requests/s | 37,520 | 38,602 | 38,846 | +0.41% | +3.64% |
| 24 products, CPU µs/request | 106.54 | 103.55 | 102.92 | −0.39% | −3.51% |
| 24 products, user instructions/request | 1,742,973 | 1,719,490 | 1,709,268 | −0.58% | −1.91% |
| 24 products, process PSS (MiB) | 191.70 | 189.79 | 189.34 | −0.27% | −1.03% |

Values are medians. Percentages are medians of within-block changes. The
fork change accounts for most of the throughput gain. Adding guidance cost
0.02–1.71% throughput in all six 12-product runs. The 24-product differences
ranged from −0.73% to +5.84%. The observed PSS differences from guidance
were smaller than the run-to-run spread. PSS covers the running server
and its workers, excluding the compiler build and load generators.

The catalog demonstrates a limit of this approach. In all six runs the
workers installed four specializations with 16 inferred guard hints across
two compiled batches. The promoted function had no eligible source branches.
Other bodies collected feedback but did not meet the existing promotion
criteria. The catalog thus measures probe cost and guard layout, while the
quote workload above exercises actual branch direction learning.

An earlier version probed all potential split-module anchors. Against
delayed loads alone it cost 2.64% and 2.31% throughput in a separate six-block
comparison. Restricting probes reduced the increase across 42 emitted units
from 37,561 bytes to 2,933 bytes (2,830,527 to 2,833,460 bytes, +0.10%).
This is Wasm size before native compilation. The [broader promotion
experiment](tier2-promotion.md) measures what happens when the compiler
admits larger hot functions and more cross-module calls.
