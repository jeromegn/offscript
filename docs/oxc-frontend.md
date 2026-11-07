# Oxc frontend lane

Branch: `agent/oxc-frontend`.

## Deliverable

Fix the rejected `d2ea9b4b` corpus case and recover the reported preparation
instruction increase before another Boa deletion. Merged trunk at session
start (`f92e3dba`), then merged its cache-stability and compact-name-use changes
in `24786773`. The final reference binaries are frozen from supplied main
`8d575829`; historical comparisons use the same saved reference as the failed
gate's +2.60% / +2.29% report. Nothing is pushed.

`44bc148c`: accept and lower `debugger` statements as no-ops in Oxc, matching
existing engine behavior. Removing the eager Boa retry exposed the missing
support check in an indirect eval containing a class static block.
`tests/js/oxc-debugger.js` exercises static blocks, field arrows, functions,
methods, loops and dynamic completion. Dynamic-only syntax is feature detected
and enclosed in an indirect eval string for ordinary whole-module hosts.
Both frontend cache identity tags have a fresh combined revision (`v3`).

`fae48eb5`: keep packed relocation kinds throughout encoding, emit the canonical
section once, and validate compressed runs without expanding unused kinds or
individual elements. Preserve the legacy/wide fallbacks and checked address,
run-count and section-size bounds. Existing tests compare canonical bytes,
legacy linking, unordered/full-width records, descending/zero-stride runs,
malformed varints and overflow.

`fb3d15d2`: advance the varint cursor once per value. Generated validation code
shrinks from 1,906 to 1,285 bytes; repeated fat-pointer loads/stores disappear.
No new decoded table, cache, root or host/Wasm crossing is introduced.

## Cost and ownership

The earlier report compared with a reference predating trunk's compact
relocation wire format (`c44a7683`). CPU-locked phase measurements with saved
binaries identify the increase outside replacement Oxc lowering:

| base.js Bowser phase | Historical reference | Previous lane |
| --- | ---: | ---: |
| Direct preparation | 684.69M instructions | 677.70M |
| Encode link records | 11.83M | 26.89M |

The compact format also increased link decoding. This session reduces that
recurring per-operand work, keeping its smaller wire representation. The common
positive-threshold preparation path does not enter the removed Boa retry.

Single-pass encoding replaces an entire operand traversal with one overlapping
bulk header move. The output remains byte-identical to the previous canonical
format. The output Vec releases growth capacity before the immutable unit is
retained; allocator retention and temporary realloc copies still count toward
process RSS. Validation borrows the existing bytes and keeps only scalar state.
Trunk's bounded name-use scratch dies with append. No unit schema changed.

## Checks

- Final `--lib`: 421 passed, 20 ignored; zero failures.
- Filtered encode-checked threshold 2: eight variants, 56 interpreter entries,
  22 compilations; zero failures.
- Independent infinity: eight variants, zero regressions, zero heat promotions,
  first-use native contexts or first-call native bodies.
- Filter: `oxc-debugger,tier0-initializer-contexts,tier0-data,tier0-literal,`
  `tier0-reloc` (four scripts).
- Both affected scripts pass ordinary whole-module regression runs at default
  and unoptimized settings (four variants).
- Test262 `language/statements/debugger`: 4/4 at both optimizer settings.
- Protected-path check and `git diff --check` pass.
- No full corpus, checkpoint gate, full Test262 or Zoo gate was run.

## Measurements

CPU 19 under its shared lock; three interleaved instruction/cycle runs and
seven process-memory runs. Reference is frozen supplied main `8d575829`.

| Bowser preparation | Instructions, main / lane | Peak KiB, main / lane | Faults, main / lane |
| --- | ---: | ---: | ---: |
| print(0) | — | 32,072 / 32,388 | 2,175 / 2,146 |
| base.js | 872.23M / 854.57M (-2.02%) | 71,520 / 71,768 | 18,147 / 18,038 |
| TypeScript | 1,323.27M / 1,300.90M (-1.69%) | 97,100 / 97,240 | 25,201 / 25,159 |

Base encoding is 23.68M / 13.62M instructions; linking 33.14M / 27.81M.
Against the historical failed-gate reference: base 853.24M / 854.44M (+0.14%);
TypeScript 1,297.12M / 1,300.75M (+0.28%). Most of the prior +2.60% / +2.29%
increase is recovered; a small residual remains. No further Boa deletion was
started. A four-token validation shortcut measured slower on both payloads
and was discarded.

Cycles remain within 0.7% of current main; no general CPU-time gain is claimed.
RSS is effectively flat, with all deltas below the host's roughly 3 MiB floor
variation. Small fault differences also changed sign between cohorts; no
resident-memory or fault reduction is claimed from these changes.

Release CLI ELF text, including startup text: 47,789,952 bytes versus supplied
main's 48,352,064 (562,112 fewer). This is the entire unlanded branch comparison,
not an isolated change measurement or resident-memory evidence.

Final candidate vs QuickJS-NG (`vs-quickjs.py`, seven runs):

| Workload | Wall s, lane / QJS | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .015 / .002 | 34.4 / 15.7 | 2,110 / 232 |
| base preparation | .174 / .159 | 73.1 / 34.9 | 18,003 / 8,603 |
| TypeScript preparation | .256 / .241 | 98.1 / 66.2 | 25,133 / 16,637 |
| page | .203 / .171 | 64.6 / 35.2 | 16,570 / 8,651 |

QuickJS retains its memory/fault advantage. No wall-time win is claimed. Separate page cohorts measured main/lane
.184/.203 s; a back-to-back repeat narrowed this to .189/.196 s, with both
at 191 ms user+sys. QuickJS also shifted between cohorts. A three-run paired
page count is 1,182.11M / 1,164.75M instructions (-1.47%); cycles are within
0.5%. Both binaries produce the same page check output. The lane remains slower
by wall time in these cohorts; equal repeat CPU time and lower instructions
leave that wall-time difference unresolved.
Raw receipts, frozen binaries and rejected experiment logs live under
`target/oxc-session37/`; final retained results are `perf-varint*`, `rss-varint`,
`vsq-varint`, and `size-varint.txt`.

## Integration selections and remaining work

Use Test262 selections `language/statements/debugger`, `built-ins/eval`,
`built-ins/Function`, `annexB/language/expressions/assignmenttargettype`,
`language/statements/class`, `language/expressions/tagged-template`,
`language/module-code`, and `language/expressions/dynamic-import` for all
unlanded frontend commits on this branch.

Boa remains linked. Earlier branch commits removed ordinary script, module,
deferred-body and eager dynamic-unit fallbacks; this session fixes and measures
the prerequisites instead of starting another large deletion.

Finish the small remaining compact-decoder preparation cost before the next
large deletion.

1. Port tiered contextual eval and dynamic-function shell preparation from
   `src/script_frontend.rs` / `src/units.rs`, including native creation and island
   outlining in `src/lazy.rs`. Preserve bytecode below threshold, lexical/class
   grants, helper scope selection and iterator semantics.
2. Remove the Boa scope adapter and migrate shared JAWSM AST/interner types,
   preserving identity, ordering and UTF-16 behavior.
3. Delete `vendor/boa-*` and Cargo entries, then measure matched ELF text,
   preparation instructions, process RSS and faults.

The pre-existing threshold-zero top-level arrow eval `new.target` issue in
`tier0-eval-function-environments.js` reproduces in the pre-session CLI.
