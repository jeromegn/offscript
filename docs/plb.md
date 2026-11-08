# PLB lane handoff

Scope: spectral-norm only; tooling/docs only. Started with the required
`git merge test262/trunk` (merge `aa9bd1cb`). Native binarytrees work is untouched.

Changed `scripts/plb-compare.py`: single-threaded spectral-norm inputs 2000/4000,
conditional 8000 (4000 median <30 s), SharedArrayBuffer + offset alias probes,
one original native TS attempt, explicit unsupported upstream worker source,
and clear unavailable calibration reporting. Existing binarytrees report is
byte-identical when regenerated. Source adaptation records exact line edits/hashes.

Upstream 6.js requires worker_threads/os; it is unsupported by this harness.
Every JS engine instead runs clearly labelled 7-erased.js from sequential 7.ts,
erasing only five parameter-annotation lines. Checked TS needs six non-null
assertions on four bounded-read lines; they erase completely. Native TS receives
only the argument substitution, fails once with `function requires an explicit
return type`, and is not rewritten. Hermes V1 lacks SharedArrayBuffer; all other
requested dynamic engines pass aliased offset Float64Array views and fixtures.

Newest release at measurement start: aca8f7c0, SHA a0603f2a669d…; it predates this branch's
existing 583d4064/f1184e8a linked-hint fix. Default hinted/plain linked Wasm is
byte-identical (14,408 B), zero typed entries/calls, and ~280.339G user instructions
at 2000. Do not interpret its small wall difference as a hint gain.

Whole-module diagnostic proves hints reach a (one separate typed entry), au and
atu (one guarded entry each, two parameter guards each). There are zero typed
call rewrites: captured a is loaded through enclosing EntriesArray, not a tracked
callee identity. Three interleaved instruction pairs: 265.395G off →
237.312G on (10.58% fewer); five separate wall pairs:
13.692 → 12.383 s (9.56% lower). This is a labelled diagnostic, not a
default-CLI score. Whole peak RSS includes full runtime compilation.

Profile (CPU 15, warmed linked unit, 499 Hz cycles:u): 53.50% shared-buffer /
typed-array / index helpers, 9.40% Number boxing, 4.56% generic scalar dispatch,
6.77% a and 10.20% au/atu. a is not inlined; both numeric arguments and its return
are boxed. Counts grow 160M / 640M / 2.56G with the three inputs. Cached ELF symbols
resolve the profile without /tmp maps. No runtime optimization was attempted.

Main comparison: CPU 14, both locks, five rotating interleaved repetitions;
115 scored executions pass, plus official 100_out and both large-input oracles.
Load 34.63–62.71; 15/15 sets >16, so absolute times need a quiet rerun.
8000 skipped: ferro-ts-hints, ferro-ts-no-hints, ferro-js, quickjs-ng.
Measurements, ratios, per-input wall/RSS/CPU and exact failures are in
`docs/plb-comparison.md`; raw data remain `target/plb/spectral-main*`,
`spectral-diagnostics/`, `spectral-audit/`, `spectral-whole-control/`.

Validation: Python syntax, simulated 29/30 s gating and wrong-output suppression,
real fixtures/oracles/all scored samples, binarytrees report compatibility, and
`scripts/agents.py check --path .`. No checkpoint gate/build was run.
Test262 directories for this commit: none (tooling/docs only). If also landing
the pending hint-fix ancestors, retain `language/expressions/addition` from the
previous session (already passed with both optimization settings).

Memory/cost review: generated sources are small; normalization streams output;
result bookkeeping is bounded by configured inputs × engines × repetitions.
Missing APIs/native rejection are probed once, with no repeated doomed runs.
Caches retain fixed runtime artifacts and clear benchmark units before each run.
There is no claimed engine RSS win; boxing and shared-record lookups remain.

Next: publish the release containing linked-hint propagation and repeat the same
comparison. Then route guarded closure-slot callee identity / linked typed dispatch
and shared Float64Array access to runtime lanes. Preserve aliasing, mutation,
bounds and growable-buffer behavior. Node's published 6-m.js is parallel, so it
cannot calibrate this sequential JS variant; spectral calibration is unavailable.
