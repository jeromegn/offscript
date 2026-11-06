# Direct-path lazy emission

Branch `agent/lazy-emit`. Convergence merge: `256ea5bf`, parents `7932d592`
and `69e0fa3d`; it can be gated independently of the later lazy-emission commit.

## Implementation

The merge retains prep-no-boa's direct oxc preparation, class/object methods,
regexp/template/suspension recipes, batching and identity fixes, and this lane's
deferred creation plans and shared runtime lookups. The lazy eligibility scan
now rejects `using`/`await using`, including for-head declarations, rather than
promising bytecode the range emitter cannot produce.

Direct preparation now emits headers for eligible functions and arrows. First
call reparses the bounded function range and installs bytecode through the
existing host callback, without compiling a native module. Hot functions still
promote normally. Factories keep their Scope layouts and child-creation recipes;
placement preserves and relocates the creator-table pointer after direct recipe
lowering consumes the creation list. Leaf headers use the absent-table sentinel,
not address zero. Final unit cache identity: `tier0-direct-lazy-emission-v63`.

The full oxc parse/semantic pass still validates every body before execution.
Range reparsing keeps the existing 32 KiB and contextual eligibility guards;
constructors, class/private/super contexts, complex nested layouts and islands
retain eager bytecode. On the combined dom-shim/base page, 13,539 / 15,602 bodies
(86.8%) defer; 2,063 remain eager. There are zero selected first-call native
bodies on that page. This is guarded lazy emission, not universal laziness.

## Cost and ownership

Avoided work scales with cold eligible bodies: instruction emission, symbolic
operand vectors, name/string conversion and guest bytecode placement. Headers,
descriptors, validation and static-name collection remain eager. Preparation
releases its AST; source ownership is unchanged. First calls pay a bounded parse,
semantic analysis, emission, canonical-name lookup and Store copy. The immutable
symbolic cache remains bounded to 256 entries / 4 MiB; Store data remains private.
No additional cache, unbounded queue or per-call native compiler view is added.

## Correctness

Logs and raw receipts: `target/lazy-session/` (uncommitted).

Convergence checkpoint, before the new regression fixture:

- Library: 343 passed, 5 failed, 19 ignored. Failures are exactly the five known
  upstream failures listed in `docs/prep-no-boa.md`.
- Encode-checked linked and independent corpora, each at inf and 2: 774 variants
  per run, 770 pass. Only `class-constructor-locals.js` and
  `tier0-class-body-context.js` fail, each in both compiler configurations.
- Linked inf: 5,915,960 interpreter entries / 156 native compilations;
  linked 2: 9,299 entries / 2,996 native compilations.

Lazy-emission checks:

- Focused independent corpus: 36/36 variants pass at inf and 2. The final leaf
  sentinel change passes the same infinity selection and the focused unit test.
- New JS fixture passes ordinary js_regressions. It exercises cold reflection,
  mutable factory captures, arrow factories, defaults/rest, methods and generators.
- Focused Rust unit checks header-only cold storage, factory plans, actual zero
  linked native compilation attempts at infinity and positive tier-up at 2.
- Test262 `language/expressions/function` and `language/expressions/arrow-function`:
  1,127/1,127 variants pass at threshold 2, both with and without optional passes.
- `scripts/agents.py check --path .` and `git diff --check` pass.

The inherited prep-no-boa infinity assertion forbids heat promotion and native
compilation of bytecode-backed bodies. It permits unsupported native-only bodies
and preparation helpers, including deferred with/resource script contexts.
This is weaker than literally zero native compilation: restoring the old total-
zero assertion gives 118 failures rather than four. The direct using-in-for-head
case has one native preparation context and zero first-call native bodies; its
false lazy eligibility is fixed, but that unsupported context remains native.

## Measurements

Release probes built with `scripts/agent-cargo.sh rustc --release --example tier0_prepare`; `prepare-measure.py --phases=total --details=none`, CPU 10,
three repetitions, one compiler thread, fixed runtime cached, source cold.
The table reports Bowser medians in millions of user instructions; page is the
sum of all eleven YouTube resources, not a combined-source compile.

| Source | Convergence | Lazy | QuickJS-NG |
| --- | ---: | ---: | ---: |
| base.js | 1518.884 | 1133.763 | 1587.878 |
| dom-shim.js | 5.583 | 5.282 | 2.461 |
| inline0.js | 64.425 | 64.288 | 137.039 |
| inline1.js | 13.122 | 13.121 | 36.895 |
| inline2.js | 2.945 | 2.944 | 4.822 |
| intersection-observer.min.js | 3.455 | 2.558 | 3.165 |
| network.js | 9.405 | 7.287 | 9.077 |
| scheduler.js | 5.564 | 4.271 | 5.139 |
| spf.js | 27.378 | 20.329 | 25.448 |
| web-animations-next-lite.min.js | 27.249 | 21.369 | 35.321 |
| webcomponents-sd.js | 44.974 | 33.725 | 45.754 |
| **Page sum** | **1722.986** | **1308.938** | **1892.997** |
| typescript.js | 2301.234 | 1807.593 | 2250.810 |

Base unit Wasm shrinks 3,686,877 -> 1,647,141 bytes; TypeScript
5,212,718 -> 2,488,068. Both retain the shared entry / 4,096 native-text bytes.
No isolated resident-memory reduction is claimed. Dom-shim still misses the goal:
all 149 bodies defer, but 4.72M frontend + 0.55M linking instructions remain.
A frontend-focused change, rather than further body deferral, is needed there.

End-to-end `e2e.py`, three cold loads per policy, correct output in every run:
tiered median 7.622G instructions / 1.239 s / 185,336 KiB peak RSS; eager
158.492G / 22.566 s / 771,584 KiB. This compares policies, not just lazy emission;
wall times are noisy and these RSS figures include compilation and execution.

## Integration and next step

Gate the convergence commit first if desired. Gate the lazy commit with the
full linked/independent corpora; only focused selections were repeated after it.
Relevant Test262 directories: `language/expressions/function`,
`language/expressions/arrow-function`, `language/expressions/class`,
`language/expressions/object`, and `language/statements/using`.
Next: reduce small-script frontend/descriptor setup cost, then extend bounded
range emission to more contextual bodies with relocation/context coverage.
