# PLB lane handoff

Scope completed: rerun linked spectral-norm hints only; documentation-only.
Required initial `git merge test262/trunk` was already up to date.
Probe: `offscript-main-8b7618cf`, SHA-256 `1737cb97815d34f3a04bcc8335557fbf1abbadc3f0291f25f13b2fc216ed204f`;
it contains the linked-hint fix landed in 937395bf. No build or engine changes.

Only four scored engines: offscript-ts-hints, offscript-ts-no-hints, offscript-js, quickjs-ng.
Inputs 2000/4000, five rotating interleaved timed runs plus three separate
interleaved instructions:u runs each. CPU 14, both lock aliases; retained fixed
runtime artifacts, benchmark/native-unit caches cleared each Offscript invocation.
All 40 timed and 24 counter outputs pass; Deno/Node validate official 100_out
and agree on each large-input oracle. Four shared-buffer alias probes pass.

Hints lower median wall by 13.50% / 13.50%,
and user instructions by 16.97% / 17.00% at 2000/4000.
Hinted TS / QuickJS-NG wall: 1.067x / 1.055x.
These compare hint settings within the same binary, not engine revisions.
Host load 21.89–47.14; absolute times need a quiet rerun.
Peak RSS includes checking/compilation and retained capacity; no memory win claimed.

Linked unit at 2000: 15,702 B hinted / 14,408 B unhinted (+1,294 B, +8.98%).
Counters: hinted_functions=3, hinted_instructions=199, typed_functions=0, typed_calls=0.
a has inline Number guards; au/atu each have two numeric-array parameter guards.
There are no separate typed entries and no typed-call rewrites.
Hinted a uses JSFunc/JSArgs; unhinted a has a scalar entry. The inner loops still
load a from the enclosing EntriesArray, box both indices, call fs_call_scalar2,
and consume a boxed return: 160M/640M calls. No new profile was collected.

Results, older controls clearly labelled, source adaptations, audit and exact
reproduction recipe: docs/plb-comparison.md. Raw rerun data/driver/audit remain
under target/plb/spectral-fixed/. Previous broader raw results are retained.
The pinned upstream sources and tooling are unchanged. No input 8000/native
retry/new Deno, Node, Bun, Hermes or jitless scores in this restricted rerun.

Validation: fixture/oracle agreement, all 64 measured outputs, source/probe
identity checks, decoded linked guards/calls, and scripts/agents.py check --path .
Test262 directories: none (documentation only). No checkpoint gates were run.

Memory/cost review: generated source and result retention are bounded by this
selection. Runtime artifacts are reused and benchmark units are purged; source
normalization streams output. Larger hinted unit is reported, not hidden.

Stop here. The typed-arrays lane owns shared-array/boxing costs; native-ts owns
native mode. Closure-callee/typed-dispatch work needs its own scoped validation.
