# Lazy tier-0 emission

## Measured preparation (one isolated run per window)

Base.js, 2,658,706 bytes; instructions in millions:

| Window | ede4e098 | This lane |
| --- | ---: | ---: |
| oxc parse | 349.470 | 349.468 |
| oxc semantic | 231.800 | 231.802 |
| Bytecode / deferred planning | 802.276 | 387.569 |
| Preparation facts | 367.922 | 334.928 |
| Four oxc windows | 1,751.468 | 1,303.768 |
| Complete independent-unit preparation | 8,726.601 | 7,830.632 |
| QuickJS-NG supplied compile-only reference | 1,588.000 | 1,588.000 |

Emission/planning instructions fall 51.7%; complete preparation falls 10.3%.
The four oxc windows are below the supplied QuickJS reference; complete
preparation remains 4.93 times that reference. These are the agent `test262`
profile and Bowser independent-unit probe, not the earlier 4.9G checkpoint's
configuration. Compare the matched before/after runs above. No checkpoint gate
or new QuickJS measurement was run.

Small-script complete preparation, millions of instructions:

| Script | Before | After |
| --- | ---: | ---: |
| dom-shim.js | 102.314 | 101.690 |
| inline0.js | 315.773 | 315.551 |
| inline1.js | 116.925 | 116.965 |
| inline2.js | 63.796 | 63.823 |
| intersection-observer.min.js | 71.282 | 69.085 |
| network.js | 105.082 | 99.992 |
| scheduler.js | 82.987 | 79.945 |
| spf.js | 210.676 | 193.871 |
| web-animations-next-lite.min.js | 217.531 | 202.462 |
| webcomponents-sd.js | 314.143 | 287.358 |

[Compact receipt](benchmarks/lazy-emit.json) contains every script's separate
parse, semantic, emission/planning and facts window. CPU 10, `instructions:u`,
one compiler/Rayon thread, source cold, fixed runtime and engines outside the
window. `examples/tier0_prepare` measures snapshot/front end/native/link together
as `total`. Wall times are noisy single samples: base.js 1.951 -> 1.338 seconds.

## Implementation and scope

Preparation still parses and analyzes the complete script and validates with
the existing front end. Top-level execution/setup is prepared eagerly. Boa and
the validation path are unchanged.

13,349 of base.js's 15,451 functions (86.4%) defer emission. Leaf functions keep
a 36-byte placeholder and the existing source/identity/kind/name/length/UTF-16
descriptors. Simple factories additionally keep the existing emitter's root
Scope keys, binding flags and capture/release bits, plus a nine-byte creation
recipe per direct child. Both native children and promotion consume that same
layout. The remaining 2,102 bodies retain eager emission.

First entry reparses only its source range, with inherited strictness and the
correct declaration/expression/arrow/method grammar. In particular, a sloppy
generator declaration named `yield` must remain a declaration. Simple factories
reparse their nested bodies too; there is no range-skipping parser. Scope and
child-recipe agreement tests protect the native boundary.

Synchronous work is bounded to 32 KiB source and AST nesting at most 96.
Constructors, private/super body references, native-island owners, and factories needing
block/parameter environments keep the established eager path. Expression-bodied
arrows containing closures also retain that path. Unsupported first-call
emission or map-local canonical-name collisions use native compilation before
any function code runs. That exceptional fallback can be expensive; it is not
the ordinary emission path. This is guarded laziness, not universal deferral.

Ordinary first-call emission runs on the caller thread, without compiler-worker
admission, native compilation, runtime cloning, disk I/O or a full canonical-name
list. It borrows the runtime's name indexes. Placement copies instructions once,
borrows immutable fixups/layouts/names/literals, writes literals directly into
the final payload, and copies that payload into guest memory. Duplicate
identities forward to one emitted record; later calls take no emission crossing.
The tiered lazy identity is v49.

## First-call cost and retention

`PROBE_RUN=1` executes the prepared entry. `PROBE_REVISITS=10` links the same
immutable unit into ten additional fresh Stores. Each function is called three
times per Store; only its first call enters emission. Measured host phase:

| Function | Cold instructions | Cold time | Cached visit mean time |
| --- | ---: | ---: | ---: |
| Small arithmetic | 63,693 | 152.2 us | 8.4 us |
| 384 variable initializers | 3,805,933 | 278.5 us | 16.2 us |
| 16 KiB string literal | 770,752 | 89.1 us | 30.3 us |

Cold rows use medians of three independent processes; warm times average thirty
fresh-Store visits. Wall times remain noisy. Every eleven-visit probe records
exactly one parse/scopes/emission phase.
Warm visit instruction estimates, subtracting each separate cold sample and
dividing by thirty visits: 43,683 / 67,034 / 104,404. Phase windows exclude the outer
Wasmtime import prologue. These are bounded synthetic functions, not a measured
browser page execution.

A process cache shares immutable symbolic bodies, keyed by source/kind/strictness.
Its body/accounting budget is 4 MiB and 256 entries; the bounded hash table adds
container capacity. Admission evicts entries without keeping source text or
Store roots. Lookup/admission use `try_lock`; emission and destruction occur
outside the lock. Contention or eviction allows re-emission. Disk artifacts
remain un-emitted templates; warm reuse here is process-local, not disk persistence.

Base.js's generated unit shrinks from 3,622,621 to 1,584,377 bytes (56.3%). This
excludes the shared runtime. Preparation arenas/facts, fixed runtime/code, source
and native descriptors still cost memory. Called functions retain their old
placeholder/layout plus newly placed guest code for the Store's lifetime; the
symbolic cache adds its own bounded retention and first calls need a temporary
payload. No process RSS reduction is claimed from output size alone.

## Validation and handoff

- New JS fixture: never-run Unicode `toString`, identity/length, closures,
  factories, scoped locals, class methods/accessors, generator/async/async-generator
  calls, private method keys, eval and `new Function`; ordinary whole-module execution passes too.
- Filtered tier-0 corpus: infinity (32 cases), threshold 2 (18 cases covering
  deferred/eval, plus lazy-parse/lazy-context/suspension selections), both compiler
  configurations; all passed. Preparation tests: 7 passed. Metadata/cache tests:
  4 passed. Restored independent units reused across realms: passed.
- Test262 threshold 2, shipping optimization: 670/670 passed. The sloppy-generator
  grammar regression was also rerun unoptimized and passed.
- Lane-check directories: `built-ins/Function/prototype/toString`,
  `language/statements/generators`. Useful additional integration coverage:
  `language/expressions/arrow-function`, `language/arguments-object`,
  `language/expressions/class`, `language/statements/async-function`,
  `language/statements/async-generator`, `language/eval-code`.

Remaining emission/planning is 388M instructions and includes scans, root plans
and eager fallback bodies; profile that balance before widening the guards.
Extending immutable block/native-island plans and adding context-preserving
range skipping are the next emission steps. The approximately 6.53G outside
these four oxc windows also remains; this lane does not remove Boa or general
lowering/passes. Integrator runs lane-check and all checkpoint measurements.
