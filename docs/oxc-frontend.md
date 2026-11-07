# Oxc frontend lane

Branch `agent/oxc-frontend`; stage 4 starts at `0808908b`.

## Ordinary lazy lowering on oxc

Restored session 27's saved patch and completed ordinary lazy script/page and
independently linked script preparation. Checked oxc syntax and the engine
catalog now drive selection and native closure/stub creation. First-use bodies
also try oxc before the compatibility frontend. Tier-0 preparation remains on
its existing path; eager and threshold-zero scripts share the oxc unit path.

Selection preserves eager prefixes/profiles, immediately invoked functions,
minimum sizes and the existing runtime protocol. Direct eval, with, class-side
state, suspension and contextual arrows retain eager/general handling.
Unsupported whole scripts and contextual bodies retain Boa fallbacks.

Global block/if declarations need extra care: oxc can merge their symbols into
root vars while their closures still resolve separate lexical cells. Selection
adds these names to its non-global evidence with a top-level statement walk
that skips expressions, classes and function bodies. Ordinary global declarations keep
global recursion; parameters and named expressions keep their own bindings.

Deferred metadata follows catalog ancestry rather than source containment.
Computed method keys execute in their enclosing scope and can create deferred
closures even when their ranges overlap a deferred method. Child plans and
source descriptors are omitted only for actual deferred descendants. Tagged
template collection also skips deferred function bodies.

`tests/js/oxc-lazy-closures.js` covers mutable/independent captures, accessors,
arrows, arguments/this, declaration versus expression recursion, parameter
shadowing, Annex B retained cells, computed-key overlap, Unicode source spans,
strictness, template identity, length, names and constructibility. The existing
recovery matrix runs it at both optimization settings and both batch sizes.
Existing cache tests exercise real free records and both frontends' selection.

Literal defaults retain separate parameter/body scopes when an implicit
arguments binding would collide with a body lexical declaration. Existing
implicit-binding and Annex B rules are preserved.
The full ordinary corpus exposed this unoptimized shadowing case.
Whole-unit lazy preparation retains its existing boundary against following
eager memory-layout hints after its canonical-name prefix is placed. The
layout regression now reuses eager records while running ordinary lazy units.

Lazy cache identities changed for ordinary oxc preparation and threshold modes.
No runtime ABI or unit serialization layout changed. Tier-0 retains its
existing self-name resolution: its parent-based global-name marker is not the
stronger proof produced by ordinary selection.

## Cost and lifetime audit

For supported ordinary scripts, preparation avoids the Boa AST, compatibility
scope graph, source-position rescans and native lowering of deferred bodies.
Source hashes
are shared between selection and reflection. Eager-policy scripts avoid the
selection name set and statement walk. Selection sets/maps and catalog/arena
storage die at the compile boundary; consumed candidate maps are released after
each script, rather than retained by the runtime view.

Selection keeps one temporary Boolean per function for subtree guards.
Metadata pruning uses one temporary byte per catalog function only when there
are deferred candidates. The translator gains an empty candidate-map field;
it has no backing allocation outside preparation. Capture vectors compact
disproportionate spare capacity. Stub creation retains the existing guest
Function allocation, first-use protocol and install path. The arguments guard
adds a body scope per affected activation; ordinary literal defaults keep
their single-frame fast path. No new host/Wasm crossings are introduced.
No new runtime cache, pool or unbounded queue was added.

Remaining costs include the full checked oxc parse/catalog, compile-local
capture evidence, static-name canonicalization, the native passes, and parsing
bodies again when first called. Class-side/contextual scripts may lower more
bodies eagerly than the compatibility selector. Preparation/runtime speed,
RSS, faults, output size and build time are expectations awaiting the
integrator's checkpoint measurements, not measured claims from this session.

## Validation

Logs and comparisons are under `target/stage4/`.

- Test262: 3962/3972 at each optimization setting; zero regressions against
  recorded main `6dafff16` across the seven requested directories.
- The ten failures are the existing Function realm, direct eval new.target/
  super-arrow and try completion-value variants.
- Recovery matrix passes at both optimization settings and both batch sizes.
- Final library: 394 passed, zero failures, 20 ignored.
- New whole-module JS regression: 2/2. Cold-cache strict oxc diagnostics:
  38/38 native requests used oxc, zero Boa fallbacks.
- Full encode-checked threshold-2 corpus: 954 cases, 13050 interpreter
  entries, 4930 native compilations, zero failures.
- Full independently linked `inf` corpus: 954 cases, zero failures;
  assertions verify zero native compilation below the threshold.
- Full ordinary lazy corpus: 954 cases, 950 passed. The four failures in
  `with-statement{,-proxy}.js` match the Boa compatibility path exactly; zero
  new failures. The corpus test itself returns failure for those known cases.
- Default and `--base 0808908b` repository checks pass; staged whitespace
  check passes. No protected runner, adapter, gate or progress file changed.

Test262 directories for lane-check: `annexB/language`,
`language/statements/try`, `language/eval-code`, `built-ins/Function`,
`language/global-code`, `language/statements/function`,
`language/expressions/function`.

## Next step and risks

Migrate diagnostics, function probes, unsupported-syntax visitors and remaining
compatibility consumers, including module lazy and contextual fallback paths.
Boa dependencies remain referenced and were not deleted. Remove vendor/boa-*
only after the remaining interner/type and lowering consumers are gone; record
binary text size, print(0) RSS/faults and build time before/after that deletion.
