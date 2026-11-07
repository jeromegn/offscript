# Streaming preparation cost and gate repair

Streaming remains automatic for scripts of at least 64 KiB. Explicit body
positions and `FERROSCRIPT_STREAM_SCOPE_BODIES=off` retain their existing meaning.
The previous whole-file duplicate scope parse is already gone.

Current follow-up admits closed plain object expressions without rebuilding
semantic scopes, with general validation for methods, accessors, escaped keys,
proto setters, contextual syntax and scopes. Catalog vectors and scratch buffers
are reused within one preparation, cleared after each statement and discarded
above separate 2 MiB budgets. Owned statement state never survives reuse.

Receipts are under `target/mem-prep-gate/`. Against frozen main 9dc1de08,
three-run median Bowser instructions: previous streaming .969479G; plain objects
.951269G; catalog reuse .946571G; main .859849G; QuickJS-NG 1.587879G.
TypeScript reuse is 1.391442G against main 1.306570G and QuickJS 2.250813G.
Seven-run head-to-head reuse: base .152s / 63.3 MiB / 10743 faults; QuickJS
.174s / 34.9 MiB / 8604. TypeScript .250s / 86.2 MiB / 18663 vs QuickJS
.244s / 66.2 MiB / 16638. Timing is noisy on this host; instruction counts and
faults are stronger evidence. Base remains below the 1.0G / 11k admission target.

The previous dom-shim RSS gate failure is not reproduced: repeated same-CPU
comparisons show gaps below 3 MiB. No small-script RSS win is claimed.
Page instructions are still about 1.252G vs old main 1.170G, above the 5% gate
budget. This remains unresolved; automatic streaming must not land without repair.
The main probe symlinks advanced to 75b47ba4 during measurement, invalidating a
later manual page reference seed. Final comparisons must freeze and reseed refs.

Focused streamed semantic/emission comparisons pass. The fixture covers object
ordering, spreads, computed keys, sibling functions, hoists, external captures,
class private names and initializer state. Its encode-checked linked corpus at 2
passes both compiler variants; independent linking at inf also passes both,
asserting zero native compilation. Forced root streaming passes all 2411 variants
in `language/expressions/object` and `annexB/language/function-code` at each
optimization setting. An accidentally unfiltered earlier lib invocation also
passed 441 tests with 21 ignored; subsequent runs are filtered.

An independent-sibling fast path was tested and removed: it admitted only five
additional base statements and increased instructions. Next experiment: bounded
statement groups to amortize semantic/catalog setup while capping live AST bytes.
Integrator owns full corpora, full language/annexB coverage and checkpoint gates.
