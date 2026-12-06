# Captures lost in sequential background tier-up batches

The defect is in the native frontend's partial free-name proof, introduced by
`bb40f9bad74da2271806ba2c823d18aaebab3b90` ("Spell tier-up free names from the
runtime's names too"). A name newly allocated while compiling one body of a
batch was mistaken for a canonical interpreter name while compiling a later
body. That later body could read a captured variable from the global environment
instead of its live closure scope. An absent global throws `ReferenceError`
carrying the name; an existing global silently returns the wrong value.

That introducing commit is an ancestor of **both** `3b31ba94` and `d0023457`
(`git merge-base --is-ancestor`), so this is a latent frontend defect, not proof
of a new regression between those pins. Reusing one store across sequential
frames gives it the late-script state needed to surface. The reproduction
also works without a second realm.

## Reproduction and ordering

Baseline: `04bfd42c`. Receipt files were copied read-only into
`target/tierup-capture-bug/receipts`; the captured React bundle's SHA-256 is
`80c43f227da4583ffe8ebf73dfb29ae9dd9fa4a3717749b11ae18d5e89b5cb32`.
The first lazy script is the 8,385-byte ES6-Webpack bundle
(`1c2ea7015ec450489deb115c61a3a2b08ab040e24d9edf285c23752693eec110`),
followed by the 150,088-byte React bundle in a second realm. The engine-managed
receipt establishes this sequence:

| Ticket | Local function ids | Unit name records (`names`) | Outcome |
| --- | --- | ---: | --- |
| 1 | 68 (first script) | 0 | installs |
| 2 | 459 (React) | 4 | installs |
| 3 | 162, 356, 400 | 35 | installs |
| 4 | 259, 350, 397, 399, 438 | 154 | installs, then `ReferenceError: pl` in `Ki` |

The managed driver really is independent of the embedder's compiler callback:
`workers::enable_from_env` installs the engine's `units::script_module`
callback; its worker takes the same immutable requests and calls the same
Store-thread installation API. Both paths share the erroneous frontend proof.

The permanent regression, `realms::tests::realm_tierup_sequential_captures`, uses
the Browser runtime, `compile_lazy_script_unit`, `link_lazy_script_unit`, and
the managed deterministic one-worker driver. Each synthetic bundle has 240
outer `var` bindings and 400 inner functions. It installs a body from script A,
then warms script B in batches of one, three and five bodies, each reading 154
captures. It checks installed bodies and the original script's closure. Cases
cover one realm, two realms, and a same-named global hiding the exception.

Before the fix, the original two-realm regression throws
`ReferenceError: secondv2` after installation. It also fails with **all five**
suspect switches disabled together (`DIRECT_CALLS`, `ENCODED_DESCRIPTORS`,
`MAP_LINK_HEADER`, `MAP_LINK_NAMES`, `TIER0_BLOCK_SLOTS`, each with the
`OFFSCRIPT_` prefix and value `0`). This is not a direct-call scope or realm
identity error. The corrected test passes with the optimizations enabled.

The ignored `realms::tests::realm_tierup_react_receipt_probe` verifies the
captured bundle hash, exposes the five actual reconciler functions, and replaces
only the final TodoMVC startup with ReactDOM-module initialization. A first
script installs before React is loaded in a second realm. Warming the five
functions with deliberately missing arguments (caught during warm-up) queues
exactly ids `[259,350,397,399,438]` with the receipt's source ranges. The first
post-install `Ki` call uses a minimal fiber that takes its early bailout:
`current.memoizedProps === next.pendingProps`, tag 99, lanes/childLanes zero.
The post-install caller is an interpreted script, so a guarded native call site
is not required. Node returns `null`. Before the fix Offscript throws
**`ReferenceError: pl`**; afterward it returns `null`. This reproduces the actual failing function, not
just a similar synthetic capture. The probe has an extra eight-function module
initialization batch and its five-function batch reports 185 names rather than
154; it is not a replay of the DOM workload or every original ticket.

To repeat it with the original captured source (no engine/embedder changes):

```sh
OFFSCRIPT_CAPTURE_PROBE_SOURCE=/path/to/80c43f227da4583ffe8ebf73dfb29ae9dd9fa4a3717749b11ae18d5e89b5cb32.js \
  scripts/agent-cargo.sh test --lib -- realm_tierup_react_receipt_probe --ignored --nocapture
```

Use the usual foreground 24 GiB scope and timeout around that command. The
bundle remains an external test input; no third-party bundle is committed.

## Cause and fix

The background queue intentionally freezes its canonical-name snapshot before
its first installation. Later tier-up units must carry new names themselves:
canonical offsets assigned by earlier native installations depend on ordering
and cannot be embedded in reusable cached code. Script B can therefore have
free-name keys absent from the snapshot. This is allowed, not itself a bug.

`compile_lazy_unit` spells the free names it can recover and supplies the
unresolved keys to `oxc_native::translate`. Its partial proof used
`module.data_offset_of(name)`: that searches the mutable unit's name allocations
before the immutable canonical layers. The first body of B correctly retains
scope lookup for an unknown capture, then allocates that name in the new unit.
A subsequent body finds this **new** offset, which differs from the interpreter
free-name key in `outer.unresolved`, and wrongly concludes the name can be
resolved globally. `oxc_read` then emits `fs_global_get`, bypassing the enclosing
function's scope altogether. A multi-body batch is what makes the mutable
allocation visible to a later body. In the real five-function batch, `ii`
(id 350) references `pl` before `Ki` (id 438) is lowered; `Ki` then loses the
capture classification for that name.

The fix confines that proof to immutable shared canonical maps and compact
lookup layers. A name absent from those layers remains potentially captured,
regardless of names allocated by another body in the current unit. Its ordinary
by-name lookup is relocated at link time and reads the live closure scope.
Known names still get the existing slot/global optimizations. The frozen
snapshot, calling convention, guards and publication tables are unchanged.

Cost review: this runs only while compiling a body with unresolved free names.
It replaces the mixed mutable/immutable query with immutable queries, using the
same existing UTF-16 temporary. It adds no allocation, copied table, GC root or
retained bookkeeping, and no interpreter or call-path operation. Corrected late
captures retain the intended scope-lookup fallback rather than the unsound
global fast path; recovering slot lowering for those names would be separate
performance work.

Inspection also confirms that ordinary and published direct-call lowering,
and the constructor protocol entry, load the scope from the live callee
(`Function.scope`), rather than the temporary installer Function. No change to
those paths is needed for this defect.

No embedder-side protocol or installation-order change is required. Updating
the engine is sufficient; native cache identity includes the executable build,
so older compiled batches are not reused by an updated build.

Single-script tests usually link every capture name before the first native
installation, and one-body batches cannot expose this cross-body mutation.
What was missing was a second lazy script loaded **after** that installation,
with new captured names shared by several functions in one native batch. A
second realm matches the browser report but is not necessary for the defect.

## Bare-name ReferenceError paths audited

These runtime paths can construct an error carrying only a binding's name:

| Path (`vendor/jawsm/src/wasm.rs`, except where stated) | State read |
| --- | --- |
| `get_variable_slow`, also reached through `fs_global_get` / `fs_global_read` | supplied scope chain, canonical key, current realm's global object/prototype |
| `assign_variable` | scope chain, binding initialization/flags; missing strict binding and current global object |
| `fs_get_binding_reference`, `fs_put_binding_reference` | previously resolved nullable scope and strict-mode state |
| `fs_with_read`, `fs_with_get_global`, `fs_with_get_binding_reference`, `fs_with_put_binding_reference` | dynamic scope/object binding, current property presence, strict-mode state; global/typeof mode |
| `fs_scope_read` | scope entry metadata, lexical uninitialized marker and binding key |
| `fs_lexical_read` (also used by lexical writes) | value's uninitialized marker and provided key |
| `fs_module_slot` (`src/dynamic.rs`) | module environment's variable map and requested import/export key |

`create_reference_error` formats the canonical name (masking a renamed lexical
key when needed). Derived-`this` / duplicate-super, disposal, invalid assignment
and delete-super errors have explanatory messages, so do not match this report.
The failing synthetic case reaches the first row via a wrongly generated
global read; the captured `var` is initialized and present in its real scope.

## Validation

| Check | Result |
| --- | --- |
| `test --test js_regressions` | 873 passed, 0 failed |
| `test --lib` | 593 passed, 32 ignored, 0 failed (169 s) |
| Self-contained Browser regression | passes in the library suite |
| Actual React receipt replay | fails with `pl` before fix; passes after fix; Node returns `null` |
| `test --test cli` | 27 passed, 0 failed (60 s) |
| Interpreter corpus, threshold 2 + encode checks | 1,746 cases, 131,515 interpreter entries, 9,296 compilations, 0 failures (497 s) |
| Interpreter corpus, threshold infinity + encode checks | 1,746 cases, 26,693,659 interpreter entries, 0 compilations, 0 failures (96 s) |
| `scripts/agents.py check --path .` | passed |
| Performance gate vs baseline `04bfd42c` | passed all 54 comparisons |

Performance gate: five score repetitions, two instruction repetitions and
three compiles, alternating baseline/candidate, CPUs 2–3. Starting load average
was **2.13 / 3.23 / 4.42**. These are the gate's eager/native controls, not a
new tiered-workload study. All seven Wasm outputs (minimal plus the six Zoo
workloads) are **byte-identical** by SHA-256. Full results and both executable
hashes are in [perf-gate.json](tierup-capture-bug/perf-gate.json).

| Workload | Instructions change | Compile CPU change | Wasm output |
| --- | ---: | ---: | --- |
| raytrace | -0.001% | +5.13% | identical |
| richards | +0.001% | +1.20% | identical |
| navier-stokes | -0.001% | -0.16% | identical |
| deltablue | +0.000% | -1.42% | identical |
| splay | +0.001% | +0.19% | identical |
| crypto | -0.011% | -0.86% | identical |

Compile instruction changes were −0.006% to +0.024%; compile peak RSS changes
were −0.19% to +0.67%. The string-append scaling ratio was 3.987 (limit 4.5).
These controls show no material regression. In the real-React diagnostic batch,
before/after both carried 14,728 data bytes, 185 name records and 167,936 native
text bytes; Wasm was 105,810 → 105,745 bytes (one diagnostic compile each).

Commands run one at a time, foreground, with timeouts, inside a 24 GiB
`systemd-run --user --scope` with swap disabled. Builds use only
`scripts/agent-cargo.sh`. No Test262 or scope/process signalling was used.
Detailed logs are retained under `target/tierup-capture-bug/logs` in this
worktree. `origin/main` was fetched and merged before the full checks (already
up to date at `04bfd42c`).
