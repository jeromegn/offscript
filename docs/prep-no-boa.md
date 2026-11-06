# Oxc-only preparation gate repairs

Base: `4306de2c` on `agent/prep-no-boa`. Preserve direct data-segment indexing
and oxc-only script preparation; no whole-script Boa preparation fallback.

## Corpus repairs

- Identify creations by full byte span. Concise arrows can share an end offset
  with their returned arrow/function; end-only keys selected the wrong body.
- Deferred script entries use an unused caller-this parameter. Native script
  lowering owns its top-level/static `$this` local; duplicate names invalidated
  Wasm for roots containing static class initialization.
- Keep native owners for declaration-pattern islands that need new.target.
  The pattern ABI carries the var Scope where expression islands carry metadata.
- Computed instance fields use opaque, unit-local raw keys in their private
  captured scope. Their debug spellings must not become public canonical names
  after user maps have already interned identical strings.
- Direct CLI bytecode calls the existing timer intrinsic. Ordinary calls use
  two registers without an argument-array allocation or first-use native compile;
  spread calls use the existing bulk argument helper. Browser calls still resolve
  the browser global. The catalog carries this temporary target emission policy.

Cache identity: v55 (new bytecode timer operations and preparation behavior).
No new process cache or retained parser tree. Full-span keys add four bytes of
key payload per reachable-emission map entry; these maps die after preparation.
Raw field keys retain debug bytes but no canonical-name entry. General contextual
native compilation remains a first-use cost.

Validation: focused seven-file corpus at threshold 2, both optimizer settings:
14 cases, 110 interpreter entries, 68 native compilations, zero failures.
At inf the same selection passes 14 cases, 788 interpreter entries and 30
native compilations. Both runs include the register-leak checks.

## Logical assignment

Emit &&= and ||= with the same single-reference, conditional-store bytecode path
as ??=. Previously an ordinary logical assignment forced a native owner/root.
This avoids the invalid deferred-root path for computed class-field keys and
keeps reference/key/RHS evaluation lazy. The regression checks class keys,
getter/setter counts and single evaluation of the base and key.

Focused encode-checked corpus: 2 optimizer variants, 12 entries and 12 native
compilations, zero failures. All 16 previously lost Test262 variants pass in both fast and optimized
configurations. A broader class run was stopped after 3,350 passing variants;
full-directory comparison belongs to lane-check.

## Deferred native batching and page execution

The full-span identity fix also restores dom-shim+base execution. The plain CLI
probe prints `object,object,object,undefined`, matching the page check.

Direct initial and independent units partition native preparation contexts
separately from call-count promotions. Native contexts compile together in source
order, within one script and at most 64 KiB of total source per batch; oversized
individual contexts stand alone. Installation caches every sibling body normally,
so later evaluation creates fresh source values without recompiling helpers.
Ordinary promotions keep their configured source/adaptive/profile batch policy.

Partitioning retains only immutable batch membership. Temporary ID lists and a
one-byte-per-descriptor membership vector die after preparation. It avoids making
and discarding singleton helper batches. No host/Wasm crossing or queue is added.
This can compile unused sibling helpers and retain their native code until the
existing program/cache lifetime ends; source bytes bound each speculative batch,
not total live code or compiler IR expansion.

Focused encode-checked corpus at 2: 16 optimizer variants, 122 interpreter entries,
62 native compilations, zero failures. Boundary unit check covers exact-budget,
oversized contexts, separate scripts, separate promotions and adaptive policy.
The plain page probe drops from 1,377 singleton native batches to 23 batches;
1,551 descriptors compile instead of 1,377, with 1,369,331 vs 1,361,255 source bytes.
These counts are execution diagnostics, not an instruction/RSS measurement.

The integrator's richards samples have zero steady compiles and zero steady
interpreter entries. Its 36 native compiles occur in warmup. Thus first-use
compilation does not explain the reported +5.99% steady instruction regression.

## Promotion global-name proof

Direct preparation previously discarded the native global-name proof entirely.
Promoted functions now retain only their non-global capture keys (without fixed
slot claims) and use the existing native global-name fast path for other names.
Any dynamic scope in the original script disables that proof. Context helpers
keep their general borrowed-frame lowering. Declaration self references keep
root/global versus block-local resolution through the sparse capture list.

Expected benefit is fewer outer-scope walks per promoted global read; no new
richards measurement was run because checkpoint measurements belong to the
integrator. The saved richards samples already establish that its regression is
steady native execution rather than first-use compilation. Sparse capture tuples
add retained program data (12,920 tuples for the combined base-page probe), while
avoiding a tuple for every global reference. Actual resident memory is not inferred
from this representation change.

Encode-checked context selection: 24 optimizer variants, 182 interpreter entries,
75 native compilations, no failures. New promotion/global-name regression: both
optimizers pass. Existing direct initial/independent/cache-roundtrip linking test
passes at inf and 2 with both optimizers. Agent workflow check passes.

The single permitted end-to-end measurement (v54) completes with the expected
page output: 176.233G instructions, 20.678s, 231,428 KiB peak RSS, 23 native batches.
This greatly exceeds the supplied historical 5.03G whole-script result. Native
translation accounts for about 4.36s and Wasmtime/link for 14.62s in this run.
This identifies optimizing cold preparation contexts as a remaining major cost;
the result is not evidence of an end-to-end speedup.

Integrator paths: language/expressions/class, language/statements/class,
language/expressions/arrow-function, language/statements/with.

## Cold-context compiler tier correction

The v54 end-to-end result above exposed an incorrect compiler-tier boundary:
all tiered-program batches used optimizing Wasmtime compilation, including cold
preparation contexts whose first use blocks the script. `batch_full_tier` now
uses the quick tier for batches consisting entirely of preparation contexts.
Hot promotions retain full optimization; FERROSCRIPT_LAZY_TIER=full still forces
it explicitly. Native-cache keys include this per-batch decision and quick
compiler settings. Quick batches also skip the full-tier loop-reader pass.

The final plain page probe completes with the expected output and 23 batches /
1,551 descriptors. Its unpinned phase diagnostics are not equivalent to the
single-CPU e2e measurement. No second e2e measurement was run: final-head
instructions, RSS, richards and preparation gates remain the integrator's work.
Expected benefit is lower first-use compiler work, with potentially slower native
execution of unsupported cold descendants; no hot promotion policy changed.

Final focused encode-checked corpus at 2: 18 optimizer variants, 140 entries,
78 compilations, zero failures. Updated boundary test checks cold-versus-hot
compiler policy. Optimized Test262 context/class-loss selection: 841/841 pass;
fast context selection: 825/825 pass. Full class directories are still requested
for lane-check, along with the context paths listed above.

Final inf corpus: 18 optimizer variants, 980 entries, 18 compilations, zero
failures. Both new JS fixtures also pass as ordinary modules with default and
unoptimized options (4 cases). Final fast class-loss selection passes 16/16.
The pre-existing Cargo.lock ordering change is left uncommitted.
