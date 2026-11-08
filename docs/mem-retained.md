# WP2: remove Boa dependencies from engine metadata and diagnostics

Base: `6a73e37f` (`test262/trunk`). This session removes the duplicate Boa
capability checker and migrates independent test parsers to oxc. It does not
remove the contextual-eval compatibility compiler; WP1 owns that transition.

## Changes and cost model

- Capability reporting now runs over the already validated oxc tree in
  `tier0::Catalog`, while its arena is alive. The catalog stores only an optional
  error pointer (8 bytes); successful checks allocate no message or syntax copy.
  Eval's compatibility route reads that result instead of walking the Boa AST.
  This removes the old checker's private-name vectors and repeated callee
  `to_interned_string` conversions. It adds no parse or retained AST.
- The existing 27-case oxc/Boa capability comparison passed before deletion.
  Explicit expected results preserve those native capability boundaries without
  retaining the second checker/parser as a test oracle.
- Function-catalog tests and its optional corpus audit now validate oxc-owned
  metadata directly, including shared arrow endpoints, strictness, arguments,
  capture IDs, source ranges, and retained bytes.
- Lazy source-site boundary tests now create their two stubs through native oxc
  translation. Name-proof and binding-identity tests exercise the engine catalog.
  Syntax-error test helpers use the existing oxc early-error validator.
- The oxc module bridge passes an interned symbol to jawsm instead of constructing
  a Boa Identifier. The new symbol entry point retains lexical-rename lookup.

Ordinary page preparation already uses oxc. No substantial page RSS or CPU win
is expected from this cleanup. The remaining recurring cost is the compatibility
parse, scope materialization, reconstructed shell, and legacy selection walk.
These must disappear with WP1 rather than receive a new AST adapter.

## Validation and measurements

Receipts are under `target/wp2/`. All measurements used CPU 15 under its
host-wide flock. The requested reference symlinks resolve to `c2a4eaae`, older
than this branch's `6a73e37f` merge base; changes cannot be attributed solely to
this patch.

- Twelve focused library tests pass (catalog, binding identity, name proofs,
  source-site boundaries, capabilities and early errors).
- The migrated frontend-only audit passes base.js and TypeScript: 36,906
  function records and 100,692 bindings, with source/capture IDs in bounds.
- Four ordinary JS regressions pass: all three `function-tostring*` cases and
  `tier0-eval-contexts`.
- Both filtered corpora pass eight cases each, using those four scripts and both
  compiler options: shared/encode-checked at threshold 2, independent at inf.
  The independent run reports zero first-use native contexts/native bodies.
- Test262: **610/614 in both unoptimized and optimized settings** for toString
  and eval-code. All four failures reproduce against the reference: both modes
  of `direct/new.target-arrow.js` and `direct/super-call-arrow.js`.
- `scripts/agents.py check --path .` and `git diff --check` pass. Checkpoint gates
  and full corpora were left to the integrator.

Preparation windows, medians of three runs, Bowser configuration:

| Workload | Instructions G, ref -> current | Cycles G | Window faults | Wasm bytes |
| --- | --- | --- | --- | --- |
| base.js | 0.8674 -> 0.8610 | 0.6749 -> 0.6679 | 7,160 -> 7,125 | 285,282 unchanged |
| typescript.js | 1.2744 -> 1.2688 | 1.2015 -> 1.2377 | 11,610 -> 11,316 | 355,904 unchanged |

Whole-process preparation, two interleaved five-run experiments. Each range
spans the two experiments' summaries: least peak RSS, median faults/CPU.
CPU (user + sys) differs by less than 0.7% on both large sources in each run.

| Workload | RSS KiB, reference / current | Faults, reference / current |
| --- | --- | --- |
| print(0) | 30,276–30,436 / 32,284–32,620 | 1,650–1,659 / 1,608–1,632 |
| base.js | 60,096–60,544 / 62,448–62,648 | 10,049–10,134 / 10,027–10,044 |
| typescript.js | 82,600–82,816 / 84,496–85,356 | 17,144–17,623 / 17,123–17,309 |

RSS deltas below 3 MB are within the known host noise; **no RSS win is claimed**.
A relative cache-path run accidentally recompiled the runtime and was discarded;
these measurements use absolute work/cache paths.

`vs-quickjs.py`, seven runs, repeated with order reversed: candidate page wall
0.180 then 0.143 s, reference 0.171 then 0.138 s; matching QuickJS 0.194 then
0.155 s. Reversed-order candidate page: 63.1 MiB / 11,566 faults versus QuickJS
35.1 MiB / 8,679. CPU/RSS remain sensitive to host conditions. This is a
Boa-dependency cleanup, not a demonstrated memory improvement.

## Remaining Boa inventory

Occurrences of `boa_ast` plus `boa_parser` in the ten owned files: **127 -> 87**.
Five owned files now have zero references (`lookups`, `instruction_facts`,
`oxc_module`, `syntax_support`, and `function_catalog` except its `mod boa`
declaration, which is not a crate reference).

| File | Remaining occurrences |
| --- | ---: |
| src/lazy.rs | 41 |
| src/function_catalog.rs | 0 |
| src/function_catalog/boa.rs | 10 |
| src/lookups.rs | 0 |
| src/tier0/prepare.rs | 33 |
| src/tier0/catalog.rs | 1 |
| src/instruction_facts.rs | 0 |
| src/oxc_module.rs | 0 |
| src/script_frontend.rs | 2 |
| src/syntax_support.rs | 0 |

Every remaining owned parser call is in `script_frontend`'s compatibility syntax
parser. Remaining AST references implement the compatibility selector, summary
restoration, and native scope-layout adapter. Keep them until WP1 removes their
callers without losing Test262 coverage; then delete these paths together.

## Integration and next step

Minimal edits outside ownership:

- `src/units.rs`: two capability calls now use their existing catalog.
- `src/syntax_support/oxc.rs`: replace the test's Boa oracle with explicit results;
  production oxc capability logic is unchanged.
- `vendor/jawsm/src/lib.rs`: expose `add_identifier_symbol`; the old Identifier
  API delegates to the same lexical-rename implementation. Coordinate with WP3
  if its isolation patch moves this method.

Lane-check Test262 paths: `built-ins/Function/prototype/toString`,
`language/statements/function`, `language/expressions/class`, `language/eval-code`.
After WP1 lands, delete the compatibility helpers and `function_catalog/boa.rs`,
then rerun this selection and both filtered corpora. Do not replace legacy type
imports with aliases that keep the dependency alive.
