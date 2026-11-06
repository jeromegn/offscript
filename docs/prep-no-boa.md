# Direct tier-0 creation and evaluation

Base `5ecb6039`; branch `agent/prep-no-boa`; cache identity v59.
Preparation remains oxc-only. No native lowering or Boa parse is restored.

## Implementation

- Classes: declarations/expressions and inferred names; heritage and explicit/
  implicit constructors; methods/accessors, computed keys, fields, private
  environments and static blocks. Existing runtime helpers preserve descriptors,
  constructor checks, source text, private branding and home objects.
- Contextual method/constructor bodies use existing super/new.target/private
  bytecode. Arrows capture the shared receiver cell and home object. Private
  slots follow native declaration order, including paired accessors. Immutable
  private-name contexts are shared per class and lexical mode; the interning
  cache dies after preparation.
- Literal methods/accessors use the same typed runtime calls, preserving names,
  enumerability, source order, computed-key evaluation and home objects.
- Templates carry normalized raw/cooked UTF-16 and the native namespace/script/
  source-position identity. Existing frozen-array helpers and the site registry
  preserve identity across promotion and independently linked units.
- Generator/async declarations, expressions, arrows and methods use shared
  factory recipes with the existing function-kind markers. Generator methods
  retain their own prototype. Supported bodies suspend through existing frames;
  unsupported bodies remain native on first call. Named-expression self reads,
  typeof and assignment use the private creation environment.
- Regexp literals also use direct data. The existing regexp helpers cache a
  compiled record per evaluated site and create a fresh JS regexp each time.
  This removes the remaining 249 page preparation contexts.

A fixed typed intrinsic dispatch reads the bounded interpreter register window.
It creates no JS argument array and crosses no host boundary. Raw WAT uses the
existing flat-body encoder. Direct source/constant/namespace relocations are
recorded for the independent-unit path as well as initial programs.

Static method source ranges exclude the static modifier and following trivia,
while retaining get/set/async/generator prefixes. This fixes method promotion
and source reflection, including methods with comments after the modifier.

The direct island planner visits other declarators alongside class initializers,
and heritage/computed-key expressions. Otherwise a missing regexp site forced
base's enclosing 2.66 MB function native. This was caught and fixed before the
class checkpoint. The discarded diagnostic page run was 292.14G instructions.

## Ownership, costs and fallback

Field/static-block callbacks are internal, strictly interpreted bodies with
promotion disabled. Static blocks borrow their statement slice without copying
the oxc AST. Static initialization follows all keys/methods; instance brands
precede fields. Instance state is rooted through the constructor's unused receiver
slot and dies with it, including cycles. Static callbacks are released after use.

An initializer retains one internal Function (the existing 48-byte layout).
Instance field entries add four reference fields and an i32; their constructor's
head/tail container adds two references. Appends are constant time. Ordinary
classes without fields/brands allocate no field container. These guest objects
remain a cost relative to compact borrowed-frame initializer records.

New regexp/template local cache slots stop growing at 65,536 shared constant-table
entries. Beyond that, regexps recreate their hidden program records; templates
consult the existing identity registry. Slots and the existing template registry
live with the Store; there is no new process-global root. Cache bounds apply to
this new path, not to all pre-existing recipe constant-cache producers. A regexp
site adds 20 data bytes plus deduplicated strings; a template adds 20 bytes plus
16 per quasi, strings and the frozen arrays when first evaluated.

Preparation-only field/name maps are included in catalog memory accounting and
die after emission. Initializer callbacks and reachable function bodies are
still emitted eagerly. Field names reuse their evaluated keys through the internal callback receiver
slot, preserving UTF-16 and JS numeric formatting without Rust string copies.
Classes involving direct eval or unsupported initializer syntax retain the
complete native fallback. Pattern/context limitations remain general fallbacks.

The focused class-lifetime check passes at off/inf/2. Increasing sixteen test
buffers from 1 to 65,536 bytes leaves only 24 additional guest-heap bytes at inf.
The existing native retention remains: deltas are 1,048,448 bytes off and 982,944
bytes at 2. This is a guest-heap check, not a resident-memory saving claim.

## Telemetry

`LazyTotals` preserves total `compilations` and adds `heat_promotions`,
`first_use_compilations` and its subset `first_use_body_compilations`. Thus native
setup contexts and unsupported source bodies are distinguishable, including
cache installations. The directory classifies interpreted versus native-only
entries, including independently linked namespaces. Independent tests assert
zero heat promotions below threshold and report contexts/bodies separately.
Stats also print batch membership by construct, including speculative siblings.

## Page and preparation measurements

Single CPU, shared engines, one repetition per completed step; output matches.
Historical integrator baseline: 84.2G instructions, 23 native batches,
1,551 functions / 1.37 MB source; main was 5.03G / one batch.

| Step | Page instructions | Native batches | Remaining first-use functions |
| --- | ---: | ---: | --- |
| Classes | 22,354,468,036 | 2 | 16 objects; 3 templates; 149 suspension creators; 249 regexps |
| Objects | 22,097,410,942 | 2 | 3 templates; 149 suspension creators; 249 regexps |
| Templates | 22,079,579,904 | 2 | 149 suspension creators; 249 regexps |
| Suspension creators + regexps | 3,692,598,482 | 1 | None |

The final batch is one heat promotion (46 source bytes), not first-use work.
Final page: 0.766 s, peak RSS 240,024 KiB. Before the final source-range and metadata repairs,
a sample was 3,670,344,728 instructions / 0.742 s. These are single samples;
no steady-state or RSS improvement is inferred from them.

Final base-only `tier0_prepare base.js total`, acknowledged perf FIFO,
`instructions:u`: **3,550,368,412**, 0.664 s, shared entry, 3,686,877 unit Wasm
bytes. The class checkpoint was 3,450,399,670 / 3,598,851 bytes. Preparation is
above the supplied 1.63G result: it now emits 15,602 interpreted bodies instead of
retaining native creation owners. Lazy body emission is the next integration
priority; Boa/preparsing is not responsible for this added eager work.

## Validation and handoff

- Focused suspension/creation corpus: 30 optimizer variants pass at inf and 2
  (6,027 / 490 entries; 4 / 144 compilations before the self-binding repair).
- Independent creation selection: 20 cases pass at inf and 2, zero native
  setup contexts. The final 18-case infinity recheck has zero heat promotions,
  zero native contexts and zero first-call bodies. Six class/suspension cases
  additionally pass at 2 after context interning. Final new suspension/regexp
  selection: 4 variants, zero heat/context/body compilations at inf. Named-generator self-binding and immutable-name cases
  additionally pass independently at inf and in the threshold-2 corpus.
- Ordinary module regressions: 16 default/unoptimized cases pass; the expanded
  self-binding suspension fixture also passes both ordinary variants.
- Optimized class elements/definition: 3153/3179; object methods/templates:
  603/605. The 26 class and 2 eval-template failures also fail tiering off.
- Generator/async-generator directories: 1758/1758 fast and optimized.
  Async functions/arrows: 271/271 fast and optimized. Final named-function
  generator/async-function recheck: 707/707 optimized.
- Class retention unit, diff whitespace and agent workflow checks pass.
  The pre-existing Cargo.lock ordering change is excluded from all commits.

Lane-check directories: language/statements/class, language/expressions/class,
language/expressions/object/method-definition, language/expressions/tagged-template,
language/expressions/generators, language/expressions/async-generator,
language/expressions/async-function, language/expressions/async-arrow-function.
