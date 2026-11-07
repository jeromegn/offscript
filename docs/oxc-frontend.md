# Oxc frontend lane

Branch: `agent/oxc-frontend`; nothing pushed. Session starts with fast-forward
merge of `test262/trunk` at `9dc1de08`.

## Deliverable

Remove the obsolete JAWSM compile-time literal-eval parser, its standalone
upstream CLI, its stale standalone lockfile, and JAWSM's `boa_parser` dependency.
The maintained fork is now a library; use the repository-root Ferroscript CLI.
Repository scripts and benchmarks have no callers of the removed binary.

The removed eval branch ran only with `translator.direct_eval == false`.
It parsed string arguments before resolving their callee, panicked for valid
source, and emitted a static SyntaxError for invalid source. Without runtime
direct-eval support, calls now use ordinary callee/argument evaluation, including
shadowed `eval`. Ferroscript's classic, dynamic and deferred compilers all enable
runtime direct eval, whose identity-guarded path is unchanged.

This is a bounded parser-dependency deletion, not completion of the Boa removal.
Callable tiered eval still requires the compatibility catalog/shell/outliner.
Modules already enter through Oxc. The shared JAWSM AST/interner and root
`boa_parser` dependency remain; no `vendor/boa-*` crate is deleted in this step.
No unit format or runtime ABI changes, so no cache revision is needed.

## Cost model and measurements

The disabled legacy branch kept Boa's full-script parser/lowering specialization
reachable from JAWSM's general call translator. Removing it also removes its
source String conversion, parser/AST/interner work and compile-time panic path.
Those operations do not execute in ordinary Ferroscript preparation, so no
preparation CPU or RSS win is expected from their removal. No new allocations,
cache, copies, host/Wasm crossings or retained roots are introduced.

Release CLI `.text*`, measured with `size -A`:

| Binary | Bytes |
| --- | ---: |
| Supplied current main / isolated merged before | 47,941,344 |
| After deletion | 47,409,536 |
| Reduction | 531,808 (1.109%) |

Defined text symbols classified with `nm -S -C` shrink by 371,916 bytes for
`boa_parser` and 104,340 for `boa_ast`; these are symbol-name buckets, not a
complete attribution of the ELF delta. Remaining parser symbols still serve
contextual tiered eval. The standalone lockfile deletion is repository cleanup,
not executable savings.
Receipts and frozen before/after binaries: `target/oxc-session41/`.
Builds use `scripts/agent-cargo.sh rustc --release` and the wrapper's build limits.

The integrator's historical +2.60%/+2.29% preparation regression was recovered
in earlier lane commits already present in trunk. Phase attribution in
`9e435c1e` found direct Oxc preparation improved (684.69M -> 677.70M), while
relocation encoding grew (11.83M -> 26.89M); compact run encoding/decoding fixes
recovered that cost. This session does not claim a new recovery.

Pre-deletion verification against supplied current main (`9dc1de08`), median of
three locked CPU-15 instruction samples with `prepare-measure.py`:

| Bowser preparation | Main / isolated before |
| --- | ---: |
| base.js | 859.840M / 859.821M |
| TypeScript | 1,306.948M / 1,306.848M |

Final preparation verification against the same main, three samples on locked
CPU 14 (main / lane): base.js 859.715M / 859.857M (+0.017%); TypeScript
1,306.878M / 1,306.674M (-0.016%). These are effectively unchanged.

Final interleaved `rss-measure.py`, seven samples, locked CPU 14 (least RSS,
median faults; main / lane):

| Preparation | Peak KiB | Minor faults |
| --- | ---: | ---: |
| print(0) | 32,416 / 31,952 | 2,168 / 2,170 |
| base.js | 72,280 / 71,988 | 16,819 / 16,835 |
| TypeScript | 97,924 / 97,308 | 23,846 / 23,867 |

All RSS differences are inside host noise; no resident-memory or fault gain is
claimed. ELF size falls 764,560 bytes; rodata falls 34,688 bytes and unwind tables
46,184 bytes. File size includes nonresident metadata and is not process RSS.

Repeated head-to-head `vs-quickjs.py`, seven runs on locked CPU 14, lane / QJS:

| Workload | Wall s | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .010 / .001 | 32.1 / 15.4 | 2,147 / 232 |
| base preparation | .130 / .145 | 70.9 / 34.9 | 16,801 / 8,602 |
| TypeScript preparation | .203 / .212 | 95.7 / 66.2 | 23,817 / 16,638 |
| page | .148 / .150 | 64.9 / 35.0 | 16,532 / 8,652 |

The first run had much slower wall/CPU samples (print .040s, base .262s,
page .180s); these timings are host-sensitive. No wall-time improvement from
this deletion is claimed. Use `vsq-repeat` for the repeated receipt.

## Correctness

- Library: 435 passed, 21 ignored, zero failures.
- Whole-module `tier0-direct-eval` and `tier0-direct-eval-retention`: both pass.
- Encode-checked linked corpus at threshold 2: eight variants, 109 interpreter
  entries, 13 compilations, zero failures.
- Encode-checked independent corpus at infinity: eight variants, zero
  regressions, heat promotions, first-use native contexts or native bodies.
- Corpus filter: `oxc-tiered-leaf-eval,tier0-eval-expressions,tier0-direct-eval`.
- Test262 `built-ins/eval` and `annexB/language/eval-code`: 490/490 variants
  pass at each optimizer setting, with tier threshold 2.
- Protected-path check and `git diff --check` pass.

A misplaced filter initially started unrelated ignored tests, including external
oracles without their required environment. Those runs were stopped; only
`corpus-linked-verified.log` and `corpus-independent-verified.log` are corpus
validation receipts.

## Integration and next step

Select Test262 `built-ins/eval` and `annexB/language/eval-code` for this deletion.
The only removed user entrypoint is the unused vendored standalone CLI; the root
CLI and runtime-backed eval keep their existing behavior. Do not infer a memory
win from reduced text without the process measurements.

Next port callable eval's creation outliner/native helpers and contextual lazy
selection, preserving interpreter-only behavior at infinity. Then remove the
scope/shell adapter, migrate shared JAWSM AST/interner types and delete the
remaining root Boa dependency and vendor crates. Eagerly lowering callable eval
would violate the threshold contract and is not a substitute for that port.
