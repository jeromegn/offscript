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

Cache identity: v53 (new bytecode timer operations and preparation behavior).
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
compilations, zero failures. Class Test262 selections are running.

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
one-bit-per-descriptor membership vector die after preparation. It avoids making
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
