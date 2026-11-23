# Call-target feedback for eager classic scripts

The guarded direct-call and leaf-inlining passes already accept call-target
feedback from tier-up batches. Repeat loads in Bowser replace those batches
with a position-independent whole-script unit. This path can now use same-script
targets observed in the earlier tier-0 executions, including targets that were
compiled in different batches. The parameter-feedback transport described in
[speculative-types-census.md](speculative-types-census.md) already provides the
origin history and snapshot boundary.

## Recording and replay

The host reads call cells while draining a linked classic script's promotions.
A bytecode record carries an explicit call-feedback flag in addition to its
source-site footer. Values come from the existing interpreter sampling window.
A cell can be unseen, monomorphic, or unusable. The source, record layout and
namespace of a resolved target still go through the same checks as a batch
snapshot. The origin's history uses the exact source's SHA-256 and stores the
caller and callee's byte spans plus the call's byte offset within the caller.
Eligible targets are ordinary functions and methods in the same script. The
first unusable observation at an unknown site needs no entry. If a tracked
site becomes polymorphic or unsuitable, its tombstone remains while the table
is retained. Evicting a table forgets its tombstones. An observation admitted
after eviction still runs behind the ordinary runtime guard, and eviction
does not change the identity of a published precompile.

A history retains at most 1,024 positions per source, at most 64 source
tables and 512 KiB of accounted storage. A full 1,024-site table occupies about
24 KiB including its allocation, allowing 21 full tables on the tested host.
The 64-source limit applies to smaller tables that fit the byte budget.
The namespace computes the exact source hash on its first eligible drain
and shares it with parameter feedback. The drain borrows a tracked table
under a brief lock, reads guest call cells and validates descriptors outside
the lock, then merges the bounded observations. A capture can keep up to
1,024 new candidates plus observations for its starting tracked sites.
It also keeps a transient sorted list of unusable sites from the dispatched
records. The merge compares that list with the current retained table, so an
overlapping drain can invalidate a nomination added after the capture began.
An unusable-first drain leaves no record when the table still has no site.
No closure, store handle, code index or shape identity survives into the
snapshot. Replayed batches and eager cache hits can run without recording
more samples.

Bowser selects a Store checkpoint history from the active document when
enabling its background compiler. Same-origin frames normally share the
Store. Cross-origin ancestors receive separate agents. The old drain used the
Store's initial history for every linked script, so a document that ran in a
Store with a different effective origin could contribute to the wrong history.
Eager preparation selects the current document's history. At script link
the host compares the active policy with the origin pinned to the Store's
history.
The resulting namespace permission controls observation, cache admission and
replay. A drain also checks the active host policy once before capture. Both
checks must allow capture of parameter or call feedback.

The optional `CFB\x01` trailer holds a bounded, sorted array of 20-byte records
before the existing parameter trailer. The decoder validates its length,
source boundaries, positive spans and site ordering before reserving storage.
An empty feedback snapshot retains its previous wire bytes. An explicit
snapshot's candidate key hashes a conservative source filter of the table.
A syntax walk excludes fixed calls with more than four arguments. A site
whose later eligibility is uncertain remains in the digest. The key requires
no lowering. Default Bowser starts classic scripts lazily and looks up its
repeat-load artifacts in the stable automatic precompile slot. That key uses
source, placement, bindings and compiler policy, including the parameter
feedback switch. The lazy and batch keys distinguish the setting that changes
record placement.

Bowser attaches the origin history to a precompile or refresh request. When
either the monomorphic call count or the numeric-parameter count has at least
doubled and added at least 32 hints, the page can request a refresh. It still
uses the published artifact. The refresh is published atomically as a second
generation in the same cache slot and is final while the slot is retained.
The original and refreshed artifacts share one eviction key and byte budget.

The eager compiler resolves nominated spans against its own lowered body names
and skips ambiguous ranges. It preserves any static direct-call selection at
the site. The existing call protocol checks the actual callee's code index,
realm and flags, including the lexical-receiver check. The ordinary path runs
on a miss with the callee already evaluated. Getter and Proxy effects happen
with the ordinary evaluation order. The inline path uses the existing
leaf evaluator, including the actual callee scope. An evaluator bailout at
a feedback-only eager site joins ordinary dispatch so exceptions keep the
callee's frame. Existing static sites call the proven scalar body on bailout.
The numeric-return adapter is internal. The real body carries the source
frame and the adapter's index lets a native inlined frame recover its caller's
column when the source position is unique. Number-argument copies map to
their source bodies too. A feedback-only guarded target that may throw or
re-enter JavaScript uses the existing indexed scalar entry when the evaluator
cannot inline it. Feedback adds no reference globals or GC roots.
[Leaf evaluator details](speculative-leaf-inlining.md)

## Budgets and scope

There are at most four additional guarded sites per lowered caller and 256 per
unit. The caller's pre-existing body and the growth already visited also have
to fit the 700-instruction admission gate. A guard adds two small operand and
dispatch sequences. The inline arm is further restricted by the existing
450-instruction caller gate and the leaf evaluator's 64-instruction input and
88-instruction lowered-body limits. The compiler checks the size of a target's
scalar body before selecting a feedback-driven Number entry. Its seed must
estimate at most 1 KiB of Wasm, and the compiler shares at most two entries per
callee (boxed and split returns) and at most one entry per selected site.
This bounds the additional rewrites and copies independently of the number
of functions in the original script. The compiler prioritizes callers with
recorded innermost-loop sites, then the number of observations, then original
compiler order. Each caller reserves slots for its remaining eligible loop
sites before selecting straight-line sites. The compiler also allows at most
512 KiB of estimated extra Wasm code for call-protocol rewrites and copies,
including a helper/local allowance. If that estimate exceeds the budget, the
unit is compiled once more without the call table.

`FERROSCRIPT_SCRIPT_CALL_FEEDBACK=0` turns off this transport.
`FERROSCRIPT_DIRECT_CALLS` and `FERROSCRIPT_SPEC_INLINE` retain their existing
control over feedback and leaf inlining. `FERROSCRIPT_DIRECT_CALL_STATS=1`
adds a source-hash-keyed census to the compiler diagnostics. Its candidates
are calls seen by the direct-call rewrite (scalar, split and supported
collection intrinsics).

Cross-script feedback would need to identify the target by source digest
and span, resolve a typed entry across independently linked artifacts, and
check its availability and realm on each use. A direct cross-unit entry
would also need to participate in unit retirement and cache ownership. The
same-script transport uses guards already supported by the compiler, so no
new cross-unit link protocol is required.

## Initial measurements before review

An embedded Browser-runtime probe trained three exact sources in a fresh Store
at threshold 2 and compiled each source once with a source-only snapshot and
once with the observed history. Parameter feedback was disabled. The probe
measured the median of five warm one-million-call runs on the page thread.
Each trained source added one direct site and one leaf inline.

| Target discovered at runtime | Plain instructions | Trained instructions | Change | Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| Callback argument | 440,002,216 | 324,002,194 | −26.4% | 10,623 → 10,791 |
| Assigned method | 513,002,231 | 400,002,204 | −22.0% | 12,043 → 12,211 |
| Function read from an object | 515,002,234 | 400,002,207 | −22.3% | 11,862 → 12,029 |

In a paired Bowser census, 17 identical classic-script sources contained
20,924 call candidates. Enabling this transport changed direct sites from
4,509 to 4,613 and leaf inlines from 46 to 52. Stockcharts’ main chunk added 66
direct sites and three inlines. The Perf-Dashboard bundle added eight and
three respectively. Wasm code across the 17 sources grew by 8,503 bytes
(+0.22%). The 16 scripts whose native generation completed in both runs
grew by 16 KiB of native text (+0.10%). Their summed worker CPU time was
17.55 s with transport off and 17.46 s with it on.

On all 32 Speedometer 3.1 suites, iteration 4–5 instructions changed +0.03%
geomean against the release browser at engine `1113f507` and −0.12% against the
same new binary with transport off. React-Stockcharts-SVG improved 3.1% and
3.0% respectively. Browser peak RSS was 1,371.9 MiB on the original binary,
1,318.7 MiB with the transport off and 1,340.7 MiB with it on. These are
whole-run measurements. Background precompilation and GC timing contribute
to the spread between runs.

## Review measurements

The history-on and history-off stack fixtures produced byte-identical text,
including with production native inlining enabled. Both reference CLIs,
`35d349da` and `1113f507`, lost the static numeric callee and the static leaf
frame in the standalone reproducer. The current whole-script CLI reports
both. The linked CLI reports the numeric target at its original call site.
The linked CLI still has a legacy native-inlining path that drops the static
leaf's frame.

Two runs of the same Bowser binary with 32 suites and five iterations saved
36 eager artifacts each. Both loaded `jquery.min.js` lazily three times.
The four-suite jQuery control saved ten eager artifacts in each arm and
also loaded `jquery.min.js` lazily three times. The 32-suite geometric mean
of instructions in iterations 4–5 changed by −0.19% with transport enabled.
React-Stockcharts-SVG changed by −1.8%. Expanded eager artifacts grew from
74,495,310 to 74,529,887 B. Browser peak RSS was 1,344.2 → 1,336.0 MiB.
Editor-CodeMirror showed +14.4% in that run, driven by one low off-arm
iteration. In an eight-iteration standalone pair its iterations 4–8 changed
by −0.9%.

The reviewer’s top-level call kernels took 8.1–8.5% fewer instructions.
The original Browser-runtime function-local kernels took 28.3–33.4% fewer.
The larger cap stress test added 256 guards and 19,773 B of Wasm. The
1,024-entry stress unit grew 19,819 B (+2.93%), with a best-of-three
frontend time of 273.8 → 287.2 ms.

The first promotion drain on the three Browser-runtime kernels added
147–1,335 instructions with transport enabled, measured on the page thread
with parameter feedback enabled and the median of 11 fresh Stores per arm.
This measurement covers `take_tier_up_requests`. In two Bowser pairs,
TodoMVC-Svelte’s first scored iteration used 2.3% more instructions in
each pair. The second used 1.6% and 0.9% more. Iterations 4–8 used 0.3% fewer
instructions in both pairs. The scored steps include tiering and other page
work as well as history capture.

## Second review measurements

The wider stack fixture gives the same text before and after training, with
either native inlining configuration. The `--link whole` CLI regression
also covers the numeric-return adapter. Compared with `1113f507`, the
runtime-linked Wasm for four of five review scripts is byte-identical with
transport off and no history. The remaining script grows 219 bytes in the
name section for the nine numeric-return bodies and their caller locations.
The static string-add bailout kernel measured a +0.0028% instruction change.
The lazy layout switch stays in lazy and batch digests. Keeping it out of
shared eager filenames preserves the hinted TypeScript disk cache.

A candidate key for a trained property-read kernel took 0.055 ms, down from
8.779 ms for compiling the same two snapshots to build the old key. The
guarded indexed scalar call in that kernel adds ten instructions per call
against a direct-call control with the same guard and target body.

Page-thread sampling of Svelte's first lazy load found an extra 3.1–3.2 M
instructions in the first Add 100 Items step in two pairs. Complete first
iterations varied from +1.5% to −1.7%. Two additional JIT-mapped pairs also
placed the repeatable increase in Add 100 Items. Samples did not isolate a
cause in feedback recording or elsewhere in the step.

The final same-binary Speedometer comparison changed iterations 4–5 scored
instructions by −0.083% across 32 suites, with React-Stockcharts-SVG at −1.9%.
Both arms completed 36 precompiles and loaded `jquery.min.js` lazily three
times. The four-suite jQuery control completed ten precompiles in each arm.
These visits did not qualify for a refresh.
