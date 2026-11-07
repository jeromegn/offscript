# Preparation: retire semantic tables before bytecode emission

Branch `agent/mem-prep`, merged `test262/trunk` at session start. This is the
first semantic-lifetime step toward streaming preparation. It does **not**
stream or release the whole-script AST, and the 60 MB / 14k-fault target is
not established.

## Change and ownership

After full parsing, early-error checking, capture/catalog construction and class
initializer emission, direct preparation of scripts >=128 KiB transfers its
reference vector into compact emission metadata and destroys the full oxc
`Scoping`. The semantic arena, symbol tables, resolved-use lists, unresolved-name
maps and per-scope hash maps no longer overlap root/reachable-body emission.
The large-script semantic tables are not returned to the preparation pool.

Emission borrows names, scope ancestry, binding ownership and capture flags from
the existing immutable function catalog. It retains two dense flags vectors and
a lazy source-independent binding index. Scopes with at most eight bindings
scan the existing catalog slice. A first wider lookup copies the flat `u32`
index and allocates one sorted-state byte per scope; each queried wide slice is
sorted once for binary search. This does not reorder catalog bindings or static
names. Reference IDs and the original vector allocation remain unchanged.
No AST/source copy, persistent cache, host/Wasm crossing or serialized-format
change is introduced. The lazy cache identity therefore does not need a bump.

Small scripts keep their existing semantic lease and pool behavior. Both paths
use the same emitter through a private scope-facts adapter. For comparison,
`FERROSCRIPT_EMISSION_SCOPES=full` keeps the full tables;
`FERROSCRIPT_EMISSION_SCOPES=compact` forces retirement even on small scripts.
These switches do not change bytecode layout or runtime policy.

Diagnostic accounting snapshots per-scope payload attribution before retirement.
`FERROSCRIPT_PREPARSE_STATS=1` now includes
`emission_semantic_capacity_bytes`, alongside the original pre-emission semantic
capacity. Diagnostics do not keep the retired tables alive.

## Cost model and remaining work

The previous lane accounting attributed ~8.6 MB of semantic capacity and ~6.2 MB
of full-body bytecode capacity to base.js. This change shortens their overlap;
these historical counts are not new measurements. The reference buffer is
transferred, flags are copied once, and the name index materializes only on a
wide lookup. Sorting visits only queried scopes. Everything dies at the compilation boundary.

Expected benefit: less live semantic storage while bytecode grows. Peak RSS and
process/windowed faults may behave differently because allocator reuse and
mapping release matter. Warm large-script preparation loses semantic-table
reuse, and sorting adds preparation instructions. Measure both cold and warm
preparation, small/large payloads and relevant concurrency before asserting a win.

Base.js is dominated by one large IIFE. Splitting only the outer script's two
statements will not release its main AST. The next structural step must handle
statement lifetimes inside that eager function body, preserve forward binding
resolution and Annex B hoisting, and avoid parsing executable syntax twice.
The whole-script parse/semantic peak still exists in this commit.

## Validation

Focused scope-transfer oracles passed with base.js and typescript.js as extra
inputs. They compare every scope's lookup/count/parent/flags, every symbol's
name/owner/flags, and every reference's resolved symbol/scope against the full
semantic tables. The transferred reference buffer keeps its address. Diagnostic
payload snapshots also match the original attribution.

The packed creation-plan oracle passed. Forced-compact filtered corpora with
`FERROSCRIPT_CHECK_ENCODE=1` passed in both compiler configurations:

- linked threshold 2: 44 cases, 740 interpreter entries, 218 compilations;
- independent `inf`: 44 cases, zero regressions, zero native heat promotions or
  first-use contexts.

Filter: `tier0-emission-scopes,tier0-preparse,tier0-annex,tier0-arguments,`
`tier0-class-context,tier0-class-field-captures`.
The new `tests/js/tier0-emission-scopes.js` also passed as an ordinary whole
module with default and unoptimized compilation. It covers forward/shared
captures, lexical shadowing, Annex B copies, mapped arguments, class self/private
captures and iteration bindings.

Local Test262: `language/expressions/class` and `annexB/language`, default and
optimized: 8,903 / 8,905 variants pass in each; two unsupported compiler variants.
No runtime failures. Full corpora and completed full `--lib` remain integrator
checks. A misplaced filter initially started full `--lib`; that run was stopped
and is not counted as validation.

## Integrator handoff

Run lane-check measurements against main for base.js and typescript.js: process
and windowed faults, peak RSS, user/sys time and instructions. No performance
measurements or checkpoint gates were run in this session, per the lane contract.
No improvement to those metrics is claimed yet.

Merge-queue Test262 directories: `language/statements`,
`language/expressions/class`, `annexB/language`, at both settings.
Use the forced-compact switch when exercising the compact path on small inputs.
Logs are under `target/mem-prep-stream/`. No gate, runner, adapter or progress
ledger was modified.
