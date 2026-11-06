# Shared runtime metadata and bounded first-call emission

Base: `cdc6bdd6`, branch `agent/lazy-emit`. No Boa lowering, native-shell
construction, parser validation, runner, adapter or gate changes.

## Ownership and cost

The per-script fork previously copied the runtime's function indexes, globals,
types, data segments and translator maps. Its matched tiny-script window costs
4.255M instructions before and 0.040M after (three-process medians, 99.0% less).

- Process-owned `Built` now retains a portable immutable runtime view, keyed by
  the existing variant/options configuration slot. `RuntimeView` contains owned
  instruction trees, never `Rc<RefCell<_>>`; Rust checks its Send/Sync boundary.
  Other compiler threads restore local IR handles/signatures once, without
  rerunning runtime generation or installers.
- Types, imports, tags, canonical data and names use Arc tables. Translator
  counters/bindings and globals have immutable bases with unit-owned overrides;
  only changed entries copy. Mutable whole-table passes retain a materializing
  fallback. Global initializer copies detach nested instructions.
- A runtime's frozen function table and indexes are shared by unit forks. Each
  unit owns its new definitions and explicit overrides. Existing function keys
  survive freezing; the separate unit namespace preserves shadowing/removal.
  Missing immutable ABI names no longer scan every runtime function.
- Writable unit data contains only its own segments. Reverse-name native
  analyses borrow the inherited runtime prefix through `all_data`; canonical
  lookups, including the binding optimizer's `arguments` key, use shared offsets.
- Read-only arity/code-entry/shared-entry caches use shared Arc/OnceLock storage
  across compiler threads. Mutable IR remains confined to its compiler thread.

The portable snapshot adds fixed runtime-owned headers/instruction storage;
worker-local function headers, global initializers and handles still restore
once per thread. Native units can detach type tables and the 18 read-body
helpers when their passes mutate them. Native analyses still scan/decode names,
and frozen/local lookups can require two table probes. No RSS reduction is
claimed. The matched host probe ELF adds 104,704 bytes of `.text` (0.25%)
and 9,600 bytes of `.rodata`, fixed per process in this build profile. All roots have the existing Built configuration or compiler-thread
lifetime; there is no source cache, request queue or guest root added here.

## First-call eligibility

Base.js now defers **13,815 / 15,451 functions (89.4%)**, up from 13,349 (86.4%).
The 466 additions are 66 root-lexical/expression-arrow factories and 400 base
constructors. Root `let`/`const` share the existing function environment and
preserve TDZ/const flags, captured cells, release maps and creator identities.
Expression-bodied arrows use the same root-only creation table as block bodies.

Only leaf base constructors without field declarations are admitted. Reparse
uses an anonymous class wrapper, and first-call placement preserves the existing
constructor flag. Derived constructors, fields (conservatively including static
fields), and constructor child closures retain the eager path. No initializer
hook can be confused with the first-call creator pointer. There is no unit
format change; the tiered lazy cache identity remains v49.

Base.js's **1,636 remaining eager bodies**, first blocking guard:

| Guard | Count | Why retained |
| --- | ---: | --- |
| Constructor fields / derived context | 634 | Initializer hooks and super/receiver state |
| Private / super context | 480 | Enclosing class/private/home-object environment |
| Nested lexical / pattern layout | 226 | Child creators need block/catch/pattern environments |
| Native island | 177 | Existing helper/site identity must be prepared |
| Constructor creation plan | 59 | Constructor creator/hook context |
| Nested non-simple parameters | 59 | Separate parameter/body environments |
| Source size >32 KiB | 1 | Bound synchronous first-call parse/emission work |

Other general guards (eval, with, block functions, suspending children, AST
depth) remain, with zero first-blocker occurrences in this base.js census.
Coverage now exposes `deferred_eligible` and `deferred_guards`; records retain
no extra per-function guard string or AST. Existing native fallback runs before
any body code if bounded first-call emission cannot support the body.

## Matched preparation measurements

Instructions in millions, medians of three independent source-cold processes:

| Script | Before | After | Change |
| --- | ---: | ---: | ---: |
| Synthetic inline, 100 bytes | 8.911 | 3.119 | -65.0% |
| dom-shim.js, 9,395 bytes | 55.998 | 51.545 | -8.0% |
| base.js, 2,658,706 bytes | 7,728.564 | 7,772.780 | +0.57% |

`examples/tier0_prepare`, agent test262 profile, Bowser quick compiler, CPU 11,
one compiler/Rayon thread, cached fixed runtime/engines outside `total`.
Snapshot/cache-key construction, frontend, native lookup and link are inside;
execution is excluded. Shared-host wall times support no latency claim. This is
not the integrator's release checkpoint. Base.js has no preparation-speed win
in these samples; the fixed-cost win is for small scripts. Unit bytes: inline
781 unchanged, dom-shim 11,576 unchanged, base.js 1,584,377 -> 1,520,882 (-4.0%).
[Samples and census](benchmarks/lazy-emit-metadata.json).

## Validation and integration

- Portable metadata equivalence on another compiler thread; shared lookup-cache
  identity; original function-key stability; inherited data borrowing; mutable
  overrides and shadow removal leave the baseline unchanged.
- Six first-call layout/eligibility tests and the existing parallel function
  worker ordering/signature test pass.
- Filtered corpus: new factories, linked units, eval roots, class constructors;
  8 cases each at infinity and 2, both compiler variants, pass. New fixture also
  passes ordinary whole-module execution in both variants. It covers TDZ/const,
  independent captures, lexical this/arguments and promotion, non-simple/block
  fallbacks, constructor return kinds, call-without-new and field hooks.
- Test262 threshold 2: 667/667 unoptimized and 667/667 optimized. Selection:
  `language/expressions/arrow-function`, `built-ins/Reflect/construct`, plus
  `language/expressions/class/elements/ctor-called-after-fields-init.js` and
  `language/expressions/class/constructor-this-tdz-during-initializers.js`.
  Initial optimized failures exposed the inherited `arguments` lookup and were
  fixed before the final rerun.
- `git diff --check` and `scripts/agents.py check --path .`: pass.

Lane-check: the two Test262 directories above; class expressions are useful
additional fallback coverage. The integrator owns Zoo, full corpus, full JS
regressions, output and release preparation gates. Next: use that checkpoint to
assess the small base.js preparation regression; larger remaining savings need
the oxc lane's direct catalog/native lowering. This lane changes no catalog
record format and retains the current Body/creation-plan seam.
