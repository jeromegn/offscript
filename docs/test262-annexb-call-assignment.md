# Annex B call-expression assignment targets

## Candidate and validation

The tested implementation is based on `78980cc30b13fb4b0b2b0bf4b1cb172c02790cbb` (strict-arrow fix). Its frozen CLI is `/data/offscript-annexb-call-assignment-78980cc-v2-cli/offscript`, SHA-256 `730afa92660a63982346638fdbc0210af9ca565b2c9b2d31166f8ee112d7f03e`.

Focused validation passed: the two filtered `boa_parser` tests each passed 1/1, and `tests/annexb_call_assignment.rs` passed 2/2. The build and test log is `/data/annexb-parser-regressions-78980cc.log`.

The full `boa_parser` library suite also had 270 passes, 16 failures, and 2 ignored tests on v2. The exact 16 failing test names match the clean baseline suite (266 passes, the same 16 failures, and 2 ignored), so there were no new parser-suite failures. Comparison log: `/data/annexb-v2-parser-tests.log`.

The matched Test262 cohort used baseline `/data/offscript-strict-arrow-delete-5951b13-cli/offscript` (SHA-256 `2346387fcfbca6678e67e87db2987c6b53986aaa9e85b6232af740666f2cfa06`) and the candidate above, with one worker, batch size 32, timeout 90 seconds, core and Annex B scopes, no sampling, and the `offscript-test262-v1` seed. Reports are:

- Baseline: `/data/test262-annexb-call-assignment-78980cc-baseline`
- Candidate: `/data/test262-annexb-call-assignment-78980cc-v2-candidate`

Both produced 137 matching `(path, mode, engine)` keys. Baseline statuses were 125 pass, 7 syntax-rejected, 3 unsupported-compiler, and 2 runtime-failure. Candidate statuses were 132 pass, 3 unsupported-compiler, and 2 runtime-failure. All seven changed variants were intended Annex B `syntax-rejected → pass` transitions; there were no status regressions.

The selection comprised:

```text
language/expressions/async-arrow-function
language/expressions/arrow-function/syntax/early-errors/arrowparameters-cover-no-yield.js
language/expressions/arrow-function/syntax/early-errors/arrowparameters-bindingidentifier-no-yield.js
language/expressions/arrow-function/syntax/arrowparameters-cover-formalparameters-yield.js
language/expressions/arrow-function/syntax/arrowparameters-bindingidentifier-yield.js
language/expressions/arrow-function/param-dflt-yield-id-strict.js
language/expressions/arrow-function/param-dflt-yield-id-non-strict.js
language/expressions/arrow-function/param-dflt-yield-expr.js
annexB/language/expressions/assignmenttargettype/callexpression-as-for-in-lhs.js
annexB/language/expressions/assignmenttargettype/callexpression-as-for-of-lhs.js
annexB/language/expressions/assignmenttargettype/callexpression-in-compound-assignment.js
annexB/language/expressions/assignmenttargettype/callexpression-in-postfix-update.js
annexB/language/expressions/assignmenttargettype/callexpression-in-prefix-update.js
annexB/language/expressions/assignmenttargettype/callexpression.js
annexB/language/expressions/assignmenttargettype/cover-callexpression-and-asyncarrowhead.js
language/expressions/assignmenttargettype/direct-callexpression.js
language/expressions/assignmenttargettype/direct-callexpression-in-compound-assignment.js
language/expressions/assignmenttargettype/direct-callexpression-in-logical-assignment.js
language/expressions/assignmenttargettype/direct-callexpression-in-postfix-update.js
language/expressions/assignmenttargettype/direct-callexpression-in-prefix-update.js
language/expressions/assignmenttargettype/direct-callexpression-as-for-in-lhs.js
language/expressions/assignmenttargettype/direct-callexpression-as-for-of-lhs.js
language/expressions/assignmenttargettype/parenthesized-callexpression.js
language/expressions/assignmenttargettype/parenthesized-callexpression-in-compound-assignment.js
language/expressions/assignmenttargettype/parenthesized-callexpression-in-logical-assignment.js
```

## Scope and cost

In sloppy code, call expressions can now parse as assignment/update/for-in/for-of targets under Annex B. The implementation preserves evaluation order so the call is evaluated before the required runtime `ReferenceError`; strict early errors remain in place. The async-call/async-arrow cover path parses the call arguments with the real parser, reuses the resulting AST if `=>` follows, and resumes normal precedence parsing otherwise. It avoids raw token scanning and its regex/template lexical-goal hazards.

The additional work is parse-time only. Ordinary expressions pay a bounded lookahead at an `async` token; async-arrow cover conversion walks parameter ASTs to validate await bindings/references. The walk is linear in those parameter subtrees and runs only when converting a cover call to an async arrow. Runtime execution has no new per-call bookkeeping from this parser change. A short Offscript-only compile probe (one warmup and three alternating pairs per fixture) measured median wall times of 3.21 to 3.18 seconds for the async-arrow fixture and 3.11 to 3.04 seconds for a non-async control; these times include process startup and Wasm generation, so they cannot isolate parser cost. Peak process RSS medians were 142,168 to 141,228 KiB and 140,028 to 140,628 KiB respectively. Each generated Wasm file grew by 131 bytes. Both runtimes produced identical checksums. These small samples do not establish a general performance change; the raw results are in /data/offscript-annexb-parser-cost-bench/run.log.

The fixed sample used the same 559 `(path, mode, engine)` keys and settings as `/data/offscript-strict-arrow-delete-test262-fixed559-candidate` (whose baseline CLI SHA is the one listed above). Baseline counts were 462 pass, 48 unsupported-compiler, 28 runtime-failure, 19 harness-blocked, and 2 syntax-rejected. Candidate counts were 463 pass, 48 unsupported-compiler, 28 runtime-failure, 19 harness-blocked, and 1 syntax-rejected. The sole transition was the intended Annex B `annexB/language/expressions/assignmenttargettype/callexpression.js` sloppy variant (`syntax-rejected → pass`); no regressions occurred. Candidate report: `/data/test262-annexb-call-assignment-78980cc-v2-fixed559`.
