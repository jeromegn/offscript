# Oxc frontend lane

Branch: `agent/oxc-frontend`. Start-of-session merge of `test262/trunk` was
already current at `c1848065`. Nothing is pushed.

## Deliverable and rejected gate

`75d3d780` fixes batch 172's rejection. The sole failing test in
`merge-batch172.log` was the CLI page's exact syntax-error output:
`run_runs_several_scripts_as_a_page_of_cached_script_units`. Eager Oxc script
preparation printed a raw diagnostic dump instead of the readable message and
one-based line/UTF-16 column expected by the direct frontend and CLI.
Script and module preparation now use `early_errors::diagnostic` for their
first parser/semantic error. Formatting scans source only on the error path;
successful preparation does not allocate or perform an extra source walk.
The existing failing CLI test passes without weakening its expectations.

The relocation change dispatches once per compact arithmetic run instead of
once per operand. Address patching remains ordered, including repeated,
overlapping, unaligned and descending addresses. Legacy records still use
the general path. Endpoint overflow and each mutable word's bounds remain
checked. No wire format changes, decoded table, cache or retained allocation
is introduced; the cache identity therefore stays unchanged.
The uncommitted six-byte varint shortcut present at session start did not
improve measurements and is removed. The cursor-once decoder remains.

Earlier unlanded changes remove ordinary script/module/deferred-body/eager
dynamic-unit Boa retries; `44bc148c` adds missing Oxc `debugger` support;
`fae48eb5` and `fb3d15d2` recover compact relocation encoding/validation costs.
The former +2.60% / +2.29% preparation increase was attributed to relocation
wire work, rather than replacement Oxc lowering, in the previous session.
No further Boa deletion was attempted while fixing the rejected branch.

## Validation

- `--lib`: 424 passed, 21 ignored, zero failures; includes the extended compact
  versus legacy linking test for all kinds, overlaps, repeats and reverse runs.
- Focused final relocation tests: 5 passed.
- Rejected CLI page test: passed.
- `oxc-debugger`, `oxc-early-errors`, `oxc-eager-dynamic-boundary`: 6 ordinary
  whole-module variants passed (default and unoptimized).
- Encode-checked filtered corpus at threshold 2: 12 variants, 96 interpreter
  entries, 29 compilations, zero failures.
- Independent filtered corpus at infinity: 12 variants, zero regressions,
  heat promotions, first-use native contexts or first-call native bodies.
- Corpus filter: the three Oxc scripts above plus
  `tier0-initializer-contexts,tier0-data,tier0-literal,tier0-reloc`.
- Test262 `language/statements/debugger`: 4/4 at each optimizer setting.
- Test262 `built-ins/eval` and `language/module-code/early-dup-lex.js`:
  21/21 at each optimizer setting.
- Protected-path check and `git diff --check`: passed.
- No checkpoint gate, full corpus, full Test262 or Zoo gate was run.

## Measurements

Saved supplied main binaries resolve to `8d575829`. All measurements use the
shared CPU 15 lock, with an additional isolated instruction/cycle repeat on
CPU 14. Three interleaved perf runs; seven process-memory runs. Receipts and
binaries are in `target/oxc-session38/`.

| Bowser preparation | Instructions main / lane | Peak KiB main / lane | Faults main / lane |
| --- | ---: | ---: | ---: |
| print(0) | — | 34,500 / 34,840 | 2,125 / 2,098 |
| base.js | 872.19M / 863.44M (-1.00%) | 74,316 / 74,232 | 18,018 / 17,827 |
| TypeScript | 1,324.41M / 1,313.74M (-0.81%) | 99,964 / 100,024 | 25,158 / 25,135 |

These comparisons include all unlanded lane changes and intervening trunk
merges. RSS differences are below the host's ~3 MiB noise floor; no resident
memory gain is claimed. The run optimization itself has no memory-reduction
mechanism. Scalar decoding, address lookup and per-word patching remain.

Isolated against the saved `c1848065` preparation binary, base link instructions
fall 27.82M -> 27.49M (-1.17%), TypeScript 44.23M -> 42.89M (-3.03%).
Total preparation instructions fall 0.03% / 0.12%. A no-shortcut comparison
confirms the six-byte varint branch adds no measurable benefit.
Cycle samples on CPU 15 were noisy. Five interleaved repeat runs on CPU 14
confirm link instruction reductions of 1.18% / 3.02%. Total cycles are
+0.41% / +0.27%; link cycles -4.84% / +3.63%. No total CPU-time speedup is
claimed. These small whole-preparation cycle differences remain a limitation.

Release CLI ELF text (`size -A`, sum of `.text*`) is 47,809,280 bytes versus
supplied main's 48,352,064, 542,784 fewer. This is a whole-branch comparison,
not resident-memory evidence or a new Boa deletion. Isolated preparation-probe
text grows 6,272 bytes, including the diagnostic fix and run dispatch.

Final `vs-quickjs.py` comparison (seven runs, CPU 15; least RSS, median faults):

| Workload | Wall s lane / QJS | Peak MiB lane / QJS | Faults lane / QJS |
| --- | ---: | ---: | ---: |
| print(0) preparation | .018 / .002 | 30.4 / 15.4 | 2,153 / 233 |
| base preparation | .209 / .172 | 69.2 / 34.9 | 17,892 / 8,603 |
| TypeScript preparation | .283 / .263 | 94.4 / 66.2 | 25,208 / 16,638 |
| page | .210 / .193 | 63.6 / 35.1 | 16,598 / 8,651 |

QuickJS still wins wall time, RSS and faults in this cohort. Do not attribute
small-process RSS differences between cohorts to this scalar optimization.
Final receipts: `perf-final-main`, `perf-final-isolated`,
`perf-isolated-repeat`, `rss-final.json`, `vsq-final`, and `size-*.txt`.

## Integration selections and next step

Use Test262 selections `language/statements/debugger`, `built-ins/eval`,
`built-ins/Function`, `annexB/language/expressions/assignmenttargettype`,
`language/statements/class`, `language/expressions/tagged-template`,
`language/module-code`, and `language/expressions/dynamic-import` for all
unlanded frontend commits on this branch.

Boa remains linked. Next port tiered contextual eval and dynamic-function
shell preparation from `src/units.rs` / `src/script_frontend.rs`, preserving
bytecode below threshold, lexical/class grants, helper scope and iterator
semantics. `Unit::OxcScript` currently keeps contextual eval bodies eager, so
routing tiered eval through that existing path would violate the threshold
contract. Then remove the Boa scope adapter, migrate shared JAWSM AST/interner
types with ordering/UTF-16 identity preserved, and delete Boa vendors/Cargo
entries. Bump the unit cache identity if its representation changes.

The pre-existing threshold-zero top-level arrow eval `new.target` issue in
`tier0-eval-function-environments.js` reproduced before this session.
