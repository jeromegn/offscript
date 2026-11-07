# Single-pass streaming preparation, enabled for large scripts

Branch `agent/mem-prep`, merged `test262/trunk` at `7f881188`.
Streaming now defaults on for scripts of at least 64 KiB. Small scripts retain
ordinary preparation. `FERROSCRIPT_STREAM_SCOPE_BODIES=off` disables streaming;
`auto` selects large outer bodies; sorted brace offsets force exact bodies.
Wire format is unchanged; lazy cache identity **v110** invalidates older units.

## Implementation and ownership

The separate whole-file scope parse is gone. Each statement parses once;
owned bytecode emits immediately. Whole-list facts resolve sibling captures,
arguments shadowing and parameter/function/var/lexical order before publication.
One in-place prologue move installs hoists and adjusts branches/handlers,
relocations, class sources, literals and closure sites.

Automatic discovery reuses the parser's existing failed 32 KiB preparser window.
It selects at most 16 direct anonymous function/arrow bodies. Unused reserved
function IDs are removed and references remapped before publication.

Closed flat expressions use fixed empty witnesses. Ordinary deferred leaves in
scope-free statements reuse validated preparser facts instead of rebuilding a
semantic graph/catalog. Unsafe headers, duplicate parameters, arguments/eval,
contextual syntax and multi-function packets retain semantic validation.
Strict-sensitive names/numerals, escaped identifiers/strings, delete, classes,
optional chains, resources and lexical contexts use the general path.
Parser diagnostics and unsupported enclosing contexts abort the transaction.
Empty witnesses validate their own template source, including on short inputs.

Static names union spellings directly and sort once. ASCII stays compact until
placement; Unicode and lone-surrogate keys retain exact UTF-16. Single deferred
plans and small wanted-function sets avoid hash tables; larger sets retain the
general implementation. Long repeated names avoid temporary owned strings.
Three remapping buffers each discard capacity above 2 MiB. Semantic reuse is
bounded at 2 MiB; oversized statement/packet capacities retire after callbacks.

Source statement ASTs and borrowed spellings die in their callback. Fixed
witnesses and their scope tables have preparation lifetimes. Whole-list facts,
final bytecode/catalogs/static names remain owned until preparation completes.
There is no new global cache/pool. Resident memory still includes runtime/code,
source, final output, largest-statement scratch and allocator capacity.

Unicode position indexing, dynamic scope, contextual packets, non-simple or
nested selected contexts, root resources, native helper ordinals and root block
function Annex B resolution retain logged, checked whole-file fallback.
Measured base/TypeScript/page runs report `fallback=none`.

## Measurements

Receipts: `target/mem-prep-single/frozen15/`; binary hashes:
`target/mem-prep-single/binaries.sha256`. Frozen binaries are `probe-frozen`,
`cli-frozen`, `probe-main`, `cli-main`. CPU 15 held its host-wide lock.
Release-equivalent agent builds: opt-level 3 including jawsm, thin LTO, 16 codegen
units, no incremental/debug assertions/overflow checks. Probe: system allocator;
CLI: jemalloc. Runtime caches were seeded; script units were cold.

Bowser preparation: three-run median billions of acknowledged instructions.

| Workload | Saved main | Prior streaming receipt | Final | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base.js | .859853 | 1.543924 | **.969479** | 1.587879 |
| TypeScript | 1.306611 | 2.131225 | **1.419761** | 2.250811 |
| page, complete CLI process | 1.169854 | 1.862909 | **1.286922** | 1.658368 |

Base cycles: main .609463G, final .581692G. TypeScript: 1.041458G -> 1.040939G.
Page cycles: 1.099256G -> .987580G (QuickJS 1.086360G). Cycles/timing depend on
host load. Instructions and process faults are stronger attributable evidence.
The <=1.0G / <=11k base admission target is met. The tighter off +5% stretch
budget remains unmet: final base instructions are **12.7% above saved main**.

Same-session base stages: separate-parse removal 1.119174G; catalog/name reuse
1.042649G; flat path 1.029581G; bounded maps/name work 1.016118G; packet facts
.969479G. Each stage has a preparation and/or vs-QuickJS receipt under this lane's
target directory; prior and final major stages have head-to-head receipts.
Final fast admission: 4,218/6,992 base and 3,499/5,326 TypeScript statements.

`vs-quickjs.py`, seven runs: median wall seconds / least peak MiB / median
process minor faults. Each Ferroscript run has a same-harness QuickJS comparison.

| Workload | Saved main | Final | QuickJS paired with final |
| --- | --- | --- | --- |
| base prepare | .174 / 70.3 / 16832 | **.164 / 61.4 / 10548** | .167 / 34.9 / 8604 |
| TypeScript | .276 / 95.2 / 23859 | **.247 / 86.1 / 17781** | .248 / 66.2 / 16637 |
| page | .209 / 64.6 / 16393 | **.189 / 65.1 / 11703** | .185 / 35.0 / 8654 |

Interleaved `rss-measure.py`, five-run medians, main -> final:
base **69.90 -> 60.74 MiB**, **16842 -> 10550 faults**;
TypeScript **94.93 -> 85.50 MiB**, **23866 -> 17786 faults**.
No small-script or page RSS win is claimed. Page wall remains about 2% behind
QuickJS; RSS remains materially higher on every workload.
CLI ELF text: 71,246,257 -> 70,862,207 bytes (-0.54%). Base unit Wasm unchanged
at 285,282 bytes; TypeScript 355,899 -> 355,904 bytes (+0.0014%).

## Validation and next step

Final focused stream/parser/scope/catalog/context/static-name/automatic-ID and
strict early-error tests: **18 pass, 3 external oracles ignored**. Includes the
parallel numeric/streaming determinism test. Ordinary JS regressions: **10/10**
variants pass. The new fixture covers hoists, TDZ, relocated handlers/literals,
long/Unicode/surrogate names and escaping closures/instance fields.

Filtered encode-checked linked corpus at threshold 2 passes all three executable
stream fixtures, both configurations. The new fixture also passes independent
linking at inf, both configurations, asserting no native compilation. Padded
80 KiB emission/packet fixtures pass automatic selection with native promotion
at threshold 2. Argument aliasing and synthetic function-ID removal are covered.

Final Test262 `language/arguments-object` + `annexB/language/function-code`:
**619/619 variants at each optimization setting**, forcing root streaming.
Earlier variable/arguments selection: 769/769 at each setting. Agent-path and
whitespace checks pass. Rust integration linking needed an 8 GiB build allowance;
that compilation memory is separate from the runtime measurements above.

Integrator: run full encode-checked corpus at 2, independent corpus at inf,
`--lib`, and Test262 language/ and annexB/ at both settings before landing.
Checkpoint gates were intentionally left to lane-check/merge automation.
Remaining costs include lexing, general semantic/catalog work for complex
packets, output/linking and runtime/code memory. Reduce the remaining instruction
premium next; do not claim the broader QuickJS RSS/page-time goal is complete.
