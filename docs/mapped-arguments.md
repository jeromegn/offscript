# Sloppy mapped arguments

Offscript now keeps an arguments object as a compact snapshot until operations need
ordinary property descriptors. For eligible sloppy functions with a simple
parameter list, the translator emits alias setup only when the function body can
access its own `arguments` binding (including through arrows) or contains an
`eval` identifier. Strict functions, arrows, non-simple parameter lists,
shadowed/absent `arguments`, and functions with no formal parameters skip both
AST scans and runtime alias setup.

Every `ArgumentsObject` has one nullable mapping field. Unmapped objects pay
only that fixed reference; mapped objects additionally allocate one record
with a scope reference, a bounded index-to-parameter-slot array, and a live
mapping count. Parameter reads and writes remain ordinary scope operations;
mapped argument reads and writes consult the scope only for mapped indices.
The record is released when the last index is disconnected by delete or
descriptor redefinition. A finalization step also drops a record with no live
index, which can occur when duplicate formal names suppress all mappings for a
short argument list, such as `function f(a, a) { return arguments; }` called
with one argument. Descriptor materialization reads mapped values without changing the
wrapper identity or property order.

The runtime tests cover writes in both directions, duplicate parameters,
computed and materialized numeric keys, descriptor changes, delete, reflection
with a distinct receiver, reassignment of `arguments`, delayed arrow reads,
generator suspension, and strict/non-simple exclusions. An AST integration test
checks computed object/class method names and nested-arrow computed names for
`eval`; direct eval execution itself is unsupported. The `with` syntax is also
not lowered yet, so its runtime behavior is outside this change.

The computed-key scanner has one `#[doc(hidden)]` public helper because the
root integration test crate needs to inspect the vendored translator's AST
analysis. The vendored `jawsm` crate is built through Offscript's patched root
dependency context; its standalone package cannot run that test independently
because the Wasm macros depend on root-provided expansion support.

## Validation

The frozen candidate was checked against the TypedArray-only baseline on all
pinned Test262 files under `language/arguments-object/mapped`,
`language/arguments-object/unmapped`, and `language/expressions/yield`: 174
variants per binary. It changed 21 variants from runtime failure to pass, with
no regressions; the remaining mapped failure is
`language/arguments-object/mapped/nonconfigurable-descriptors-define-failure.js`.
On the fixed 559-variant sample, all variant keys and statuses matched the
TypedArray baseline. Reports are under
`/data/offscript-mapped-arguments-lazy-c135394-retention-matched-{baseline,candidate}`
and `/data/offscript-mapped-arguments-lazy-c135394-retention-fixed559-candidate`.

A follow-up reduces compile-time work by checking mapping eligibility before
running either AST scan and releases empty duplicate-parameter mappings. Its
focused mapped-arguments, arguments storage/iteration/callee, arrow, rest, and
generator tests all pass, including the one-actual duplicate-parameter case.
The revised CLI is `/data/offscript-mapped-arguments-lazy-c135394-retention-cli/offscript`
(SHA-256 `a2df0c2689cd9660bcbc08abc400164b49b3601d69d3ac71c717af029f03334d`).
Its matched cohort has the same 21 runtime-failure-to-pass changes and no
regressions; the remaining failure is still
`language/arguments-object/mapped/nonconfigurable-descriptors-define-failure.js`.
Its fixed 559-variant sample also has identical keys and statuses to the
TypedArray baseline: 462 pass, 28 runtime failures, 48 unsupported compiler
cases, 19 harness-blocked, and 2 syntax-rejected.

### Offscript-only performance

The exact revised binary was compared with the TypedArray baseline using one
warmup and three measured pairs per workload. Guest elapsed-time medians in
milliseconds were:

| Workload | Baseline | Mapped arguments |
| --- | ---: | ---: |
| Ordinary sloppy calls, no arguments access | 118 | 121 |
| Mapped argument reads and writes | 156 | 137 |
| Strict arguments | 156 | 160 |
| Escaped arguments with delete | 56 | 62 |

Checksums matched for every pair. Generated Wasm grew by 3,806–3,850 bytes
across these workloads. Peak process RSS was approximately 907–911 MiB for the
baseline and 910–914 MiB for the candidate on the first three workloads; the
escaped/delete workload was approximately 921 MiB and 931 MiB respectively.
RSS is a process high-water mark that includes Wasmtime and runtime code, not a
direct measurement of live alias-table storage. The three measured pairs are a
small sample: the 3–6 ms changes in the ordinary, strict, and escaped cases are
within timing granularity/noise and do not establish a meaningful regression.
The mapped read/write workload was consistently faster in the sampled pairs;
more repetitions are needed to quantify the gain.

The `eval` scan intentionally treats any identifier named `eval` in the
function subtree as a possible dynamic access. This avoids missing computed
method names that execute in the enclosing scope, but can conservatively mark
an outer function when the identifier occurs only in a nested ordinary
function. A narrower scope-aware visitor could skip nested ordinary-function
bodies while retaining computed names and arrow bodies; it needs separate AST
tests and validation. The scan has compile-time cost only and does not run on
each guest function call.
