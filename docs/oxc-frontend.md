# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` first (`54032a16`).
Scratch and receipts: `target/oxc-session55/`. Nothing pushed.

## Deliverable

Tiered evals containing lexical `new.target` arrows reuse the checked Oxc
owner instead of retrying through Boa. Oxc lazy stubs now retain their shared
lexical BodyContext. Creation helpers load an ordinary owner's new.target
from FunctionMetadata, or borrow an arrow owner's existing lexical cell.
The interpreter and native promotion therefore observe the same receiver and
new.target, including nested and default-parameter arrows.

The setup recipe vocabulary admits the existing typed
`fs_create_lexical_arrow_context` helper. These creation helpers remain data
programs at infinity; they do not compile native code on first use. Closure
lowering reuses its checked plan rather than repeating the catalog lookup.
The recipe opcode layout changed, so the tiered lazy cache tag is fresh:
`tier0-oxc-eval-lexical-target-v116`.

This is a bounded Boa migration, not complete removal. Evals combining
new.target arrows with class islands keep the compatibility path, because
those islands still borrow ordinary frames. Ordinary lazy arrow selection,
private names, super-property/super-call contexts, initializer hooks and
callable direct eval/with retain their previous guards. The shared JAWSM AST
and vendor/Cargo removal remain outstanding.

## Cost model

The work is once per eval preparation and creation site. Accepted evals avoid
the second AST, interner and scope graph. The shared typed recipe also removes
first-use native helper compilation from this path. Existing context interning
shares the empty-private-name lexical descriptor within a compile; there is no
new long-lived cache, source copy, runtime root or pool. Lexical runtime cells
remain necessary to preserve aliasing and new.target across closure lifetimes.

Audit: the new descriptor uses the existing compile-local interning set and
Arc lifetime. Plan lookup occurs once per creation. Ordinary noncontextual
stubs allocate no descriptor. Host/Wasm crossings and per-call bytecode costs
are unchanged; retained reflected source and unsupported native helper IR
remain costs. No broad small-script RSS improvement is claimed.

## Correctness

`tests/js/oxc-tiered-eval-new-target-arrows.js` covers ordinary and reflected
construction, calls without construction, nested and default-parameter arrows,
direct eval, ordinary nested function boundaries, receiver binding, saved
closure identity and exact source reflection. It guards dynamic facilities
for ordinary whole-module execution. A focused Rust test checks Oxc admission.

Final checks:
- Library suite: 460 passed, 22 ignored; zero failures.
- Whole-module regression: default and unoptimized both pass.
- Filtered linked corpus at threshold 2, encoding checked: 8 cases,
  155 interpreter entries, 73 compilations, zero failures.
- Filtered independent corpus at infinity: 8 cases, zero regressions;
  zero heat promotions, first-use native contexts or first-call native bodies.
- Final release CLI regression passes at infinity and threshold 2, the latter
  with binary/text encoding checked; logged promotions all use Oxc.
- Test262: 360/364 variants at both optimization settings. The four failures
  are new.target-arrow.js and super-call-arrow.js in language/eval-code/direct,
  sloppy and strict. Supplied main reproduces identical failure outcomes at
  both settings; there are no new failing variants in this selection.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Lane-check Test262 directories: `language/eval-code/direct`,
`language/expressions/new.target`.
No checkpoint gates, full corpora, full Test262 or protected-file edits.

## Preparation regression audit

Exact release builds use `scripts/agent-cargo.sh rustc --release --example
tier0_prepare` and `scripts/agent-cargo.sh rustc --release --bin ferroscript`.
Before changing eligibility, five matched-release paired measurements against
supplied main show Bowser base 867.546M -> 867.410M instructions (-0.016%)
and TypeScript 1,274.523M -> 1,274.529M (+0.0005%). There is no current
preparation excess to recover. The prior handoff traced the historical report
to mismatched release/test262 profiles; d2ea9b4b was not isolated here.

## Final measurements

CPU 14 under the shared lock after tests finished. Main binaries are saved in
scratch with SHA-256 receipts. Comparisons include all trunk changes present
in the supplied-main binaries; they are not a historical isolated commit study.

Five paired Bowser preparation samples, millions of user instructions:

| Source | Supplied main | Final | Change |
| --- | ---: | ---: | ---: |
| base.js | 867.413 | 867.532 | +0.014% |
| TypeScript | 1,274.371 | 1,274.400 | +0.002% |

Five alternating cold-cache runs of 30 distinct new.target eval factories at
infinity: **1,212.615M -> 580.646M instructions (-52.12%)**. Least peak RSS
46,600 -> 36,684 KiB (45.51 -> 35.82 MiB); median process minor faults
3,688 -> 2,880 (-21.91%). Median total CPU 167.354 -> 62.496 ms;
user cycles 746.054M -> 258.784M. Instruction ranges are 1,212.151–1,212.879M
and 580.330–580.877M across the five runs. This measures cold preparation and
creation, not steady-state call throughput. Diagnostic runs confirm 30/30
main eval roots use native setup, versus 30/30 final roots using data-only setup.

Seven-run vs-QuickJS final Bowser print(0): **34.7 MiB / 1,502 faults** versus
QuickJS-NG **3.5 MiB / 260 faults**. Page 0.159 versus 0.177 s; 66.6 versus
35.0 MiB. Preparation wall times: base 0.133 versus 0.166 s; TypeScript
0.217 versus 0.245 s. These host timings are observations, not universal wins.

Five paired cached-process preparation runs, main -> final (KiB / minor
faults): print(0) 31,768/1,597 -> 34,932/1,515; base
61,920/10,124 -> 62,920/10,033; TypeScript 84,524/17,533 -> 85,600/17,472.
These RSS observations do not establish a general memory reduction; small
process RSS is noisy on this host. The small-script floor remains unresolved.

ELF text bytes: session-start probe 37,005,552 -> 37,004,976 (-576).
CLI combined `.text*`, supplied main -> final: 47,655,520 -> 47,651,808
(-3,712). There is no large deletion in this step.

Receipts: `prep-before/`, `prep-final/`, `eval-quiet/`, `vsq-quiet/`,
`rss-cached.json`, `size-*.txt`, `*-sha256.txt`, `lib.log`, `js-final.log`,
`corpus-{linked,independent}.log`, `diag-{main,final}.log`, `test262-*.log`, `run-final-{inf,two}.log`.
The discarded `rss-quiet` run used a relative cache path and rebuilt runtimes;
only the absolute-cache-path `rss-cached` comparison is valid.

## Next

Carry lexical/constructor context through class islands and initializer hooks,
then remove the contextual eval shell and Boa scope adapter. Shared JAWSM AST
migration and vendor/Cargo deletion follow. Modules, deferred native bodies
and the shared interner already have Oxc/engine owners.
