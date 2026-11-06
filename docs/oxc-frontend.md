# Engine-owned function catalog

Branch `agent/oxc-frontend`, based on `32fb5ec6` (the stage-1 validator).
Stage-1 production validation remains in force. The protected Test262 adapter
still performs its Boa preflight; this lane did not edit it.

## Representation and consumers

`src/function_catalog.rs` defines the arena-free script stencil; construction
and oxc-version-specific access live in `src/function_catalog/oxc.rs`, and the
native compatibility adapter lives in `src/function_catalog/boa.rs`.

One description is built in the existing tier-0 parse/semantic lifetime. Native
script preparation replaces standalone validation with the same checked build;
parallel native parsers move the owned description with their private AST.
No additional parse or semantic pass is introduced in those paths. Other native
module/eval parsing entry points still use their stage-1 validation/lowering.

- Function identity is stable preorder, with script ID zero. Records contain
  kind, async/generator/method flags, explicit name, parameter count and length,
  semantic/own strictness, arguments/this/new.target/super requirements,
  eval/with flags, enclosing function/scope/class IDs, and capture ranges.
- Source positions include byte and absolute UTF-16 offsets. Line/scalar-column
  positions bridge Boa; they are deliberately distinct from UTF-16 offsets.
  All positions are computed with one sparse-request source scan.
- Scope records contain parent/owner IDs and slices into one binding-ID buffer.
  Bindings carry declaration byte, mutability, parameter/capture flags, and
  register versus Scope policy. Captures resolve names to binding/scope IDs;
  unresolved globals and implicit arguments remain distinguishable.
- Classes retain parent/scope/range/heritage and private-name ranges. Eval roots
  retain inherited grammar permissions and actual enclosing private names.
  Class-self aliases and delayed initializer captures preserve the prior rules.
- Names are pooled once. No AST pointers, source copies, Boa interners, or oxc
  semantic ID types survive in the stored representation. No process cache.

The old `islands::Captures` implementation is replaced by a view of this table.
Tier-0 layout/release checks use precomputed capture bits, summaries read its
strictness, and lazy selection reads its UTF-16 source positions. Existing
bytecode rows expose `function_record(start, end)`; their function ID is row
index + 1. The lazy-emission lane should retain IDs/views of this stencil rather
than copy function descriptions. `agent/lazy-emit` was inspected at session
start; it still pointed at `ede4e098` and had no separate records implementation.

Physical bytecode layouts remain in `Body`, including its conservative choice
to place whole function/lexical layouts in Scope storage. The stencil's storage
policy is semantic/native placement, not a replacement for those ABI layouts.
No serialized unit format changed; no cache identity bump is needed.

## Native compatibility boundary

The adapter matches function identities and scope binding sets, compares storage
policies, and imports matching layouts into the existing Boa Scope cells. ASCII
names borrow their existing bytes; other identifiers use a temporary conversion.
All indexes and comparison buffers die after preparation.

Boa's collector conservatively maps simple parameters using script/body-directive
strictness, even when oxc correctly reports inherited/class strictness. The
catalog preserves that native storage policy separately from semantic strictness.
Initializer references also account for native synthetic function boundaries.
Annex B block functions named `arguments` do not suppress the implicit object.

**Boa scope analysis is still required.** A disagreement or unmatched native
scope shape retains its existing Boa layout. This is a guarded migration seam,
not authorization to delete `scope_analyzer` yet. Named-expression environments,
independent parameter/body copies, per-iteration/TDZ environments and native
initializer scopes need explicit engine environment identities before that step.
Oxc AST consumers in the existing emitter/lowering are not ported by this change.

## Checks and remaining differences

The frontend-only ignored `function_catalog::tests::scope_corpus_audit` accepts a
colon-separated `FERROSCRIPT_CATALOG_CORPUS` file/directory inventory. With
`FERROSCRIPT_CATALOG_CHECK_LEGACY=1`, it also compares the new dense capture
classification against the previous ancestor-walk algorithm, outside production.

Tests/js plus YouTube: **379 files, 5,905,454 bytes, 21,153 explicit functions,
zero unmatched function identities**, and **53,722 compared bindings**. No source
was rejected by either frontend. Capture differential checks pass. This is not
a full Wasm/bytecode binary diff.

There are **24 storage differences**, all retaining Boa's layout: 23 captured
bindings where Boa has a separate iteration/TDZ or parameter/body-copy binding,
and one conservative outer binding for nested eval (`within` in
`lexical-environments.js`). Eight of the split-iteration differences are in
YouTube `base.js`. Another 5,032 native scope visits have no one-to-one catalog
binding set and use the general fallback; the audit does not count them as equal.
These differences do not change native placement because import requires equality.
They remain work before removing the native analyzer.

Three focused Rust tests pass. `oxc-function-catalog.js` passes ordinary modules
with default/unoptimized options. Filtered threshold-2 corpus selection
`oxc-function-catalog,tier0-eval-expressions` passes **4 cases**, 87 interpreter
entries and 13 compilations. Pure expression eval avoids constructing unused
function metadata; declarations/creations retain the general fallback.

Test262 at threshold 2: `language/function-code` and
`language/expressions/arrow-function`: **924/924** in each optimization setting.
`agents.py check --path .` and whitespace checks pass. No checkpoint gates run.

## Cost and integration

Focused frontend-only audit, test262 optimized profile, CPU 4, three separate
processes; decimal MB. Legacy differential instrumentation disabled for timings.
Host contention is visible; these are wall times, not instruction measurements.
YouTube alone: 11 files, 3,785,569 bytes, 16,941 explicit functions.

| Phase | Median ms/MB | Three-run range ms/MB |
|---|---:|---:|
| oxc semantic | 14.97 | 12.39–16.36 |
| catalog construction | 10.33 | 9.57–13.34 |
| native compatibility adapter | 9.06 | 6.17–9.10 |

Actual record sizes: function 96, scope 24, binding 20, capture 20, class 32 bytes.
Estimated retained metadata (vector capacities, pooled name bytes, approximate
hash buckets): 4,030,072 bytes for YouTube; 6,125,256 across both inventories.
These are aggregate owned metadata estimates, not peak RSS or allocator-bin
measurements. Temporary tables, captures and sorting buffers are released after
construction; the parser arena is released after preparation. Source stays in
its existing owner. Deduplication precedes capture propagation, table capacities
use semantic counts, and captured-symbol queries no longer rescan references.

The bridge adds comparison work while Boa remains. No net preparation speedup,
RSS reduction, Zoo score or generated-code-size benefit is established here.
The integrator should run lane-check, including those performance gates. Suggested
Test262 coverage: language/function-code, expressions/{function,arrow-function,
class}, statements/{for-of,for-in,try,with}, and annexB/language/functions.
Next: model the remaining native synthetic/split environments, then replace Boa
analysis behind the adapter; port native AST lowering in stage 3 independently.
