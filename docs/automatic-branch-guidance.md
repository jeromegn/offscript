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
  internal inline-cache blocks. In split modules, a function must have enough
  potential specialization benefit to cover its calls back to the owner
  module. A sibling that can only be included because another function gets
  promoted does not pay for branch counters.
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
from 210.74 with mixed warm-up to 209.74 with matching warm-up. For `/slow`,
the corresponding counts were 207.75 and 206.74. Reversing the learned
direction gave the same result bodies. Timings varied under concurrent test
load. These counts demonstrate the layout effect without establishing a
throughput gain.
