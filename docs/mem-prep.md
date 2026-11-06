# Bounded function scratch, first implementation

Parent: `f39331b6`. Experimental, default off. Enable with
`FERROSCRIPT_PREPARSE_SCRATCH=1` on the independent tier-0 data preparation path.
The vendored parser hook is `ParseOptions::preparse_function_body`.
No serialized unit format changes; ordinary parsing is unchanged when disabled.

## What this step implements

Ordinary synchronous leaf functions with simple parameters are parsed with the
existing oxc grammar in a separate, reusable arena. Regex validation remains on.
A source prefix preserves original byte offsets without copying source. Each
attempt reads at most 32 KiB from the function start. An incomplete production
at that budget retries the full eager parser. Encountering a child function,
arrow or class aborts scratch early, avoiding repeated descendant traversal.

The engine callback applies the existing deferred-emission guards, then runs
oxc semantic early-error checking. It validates under strict mode conservatively:
strict-sensitive sloppy bodies retry eagerly with their actual enclosing goal.
Only accepted bodies are discarded. Errors and unsupported summaries always
retry the original parser/checker before any script executes.

Only owned declaration/free-use/context facts leave scratch. The main arena
gets a skeletal body containing function-scope declarations and one witness per
distinct free name, including read/write flags. The ordinary outer scope pass
resolves those witnesses and marks captures, including uses confined to a cold
body. Parameter and own-strict facts, `this`, `new.target`, `arguments`, static
property spellings and original source spans survive. Executable first-call
emission reparses the original range through the existing deferred Leaf path.
The skeletal AST must never be eagerly emitted.

The child parser owns its lexer state and exchanges no SourcePositions, tokens,
diagnostics or arena references with the suspended parent. A checked byte seek
resumes the main lexer after the closing brace, so an escaped following token
belongs to the main arena. Parser rollback truncates speculative summary records.

Scratch AST capacity is reused within one script, trimmed to 2 MiB after each
attempt, and released with the parser. A transient attempt can exceed that
retained cap; its source window is bounded. Semantic tables reuse the existing
64 MiB compiler-thread pool with its two-second idle expiry and explicit host
release. No new persistent roots or idle workers are added.

## Scope and remaining work

This is a general-grammar **leaf** step, not the complete general preparser.
Methods/constructors, async/generator functions, arrows, non-simple parameters,
children, nested lexical/pattern layouts, eval/with and contextual/native islands
keep the eager fallback. Unsupported computed creation keys retry the script
without scratch before scope analysis. The linked/native-shell catalog and eval
front ends continue using their existing full parse.

Remaining recurring costs: headers parse twice; unsupported prefixes retry;
accepted leaves get a separate semantic pass and the main summary pass. Scratch
lexer maps and temporary distinct-name sets are recreated per attempt. Main
scope witnesses remain AST nodes rather than packed scope records. A shared
scope-packet consumer, declaration-scope trees and child/capture summaries are
needed before handling general functions and arrows. Extend grammar sharing;
do not add a second scanner or discard cross-scope/private/eval checks.

## Validation and measurements

Focused tests compare eager/scratch captures, root bindings, lexical context and
the static-name prefix. They cover cold early errors, strict-sensitive fallback,
regex/private names and the source budget. The JS regression exercises mutation,
first-call/tier-up execution, mapped arguments, source reflection, escapes,
classes/arrows and guarded eval negatives.

Focused Rust tests and the new whole-module JS regression pass. The filtered
linked corpus passes all four preparse cases at threshold 2. With scratch enabled and WAT encode checking, the
independent corpus selection (preparse, deferred eligibility/name integrity,
class logical keys and eval expressions) passes 12 cases each at inf/2, across
both optimization settings. Function and arrow-function Test262 directories:
1,426/1,426 variants pass at both optimization settings with the option exported.
The Test262 adapter uses its native compilation path; the independent corpus
and focused parser tests establish actual scratch-path coverage. Class and
eval-code directories are left to lane-check's requested selection.

Two serial runs of three samples, CPU 10, cached runtime; combined six-sample
medians against the parent. Instructions/cycles/faults cover preparation; RSS
covers the whole process. [Numbers and hashes](benchmarks/mem-prep-scratch.json).

| Script, parent → scratch | Instructions G | Cycles G | Prep faults | Peak KiB |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1.0009 → 1.0874 | 1.2067 → 1.2846 | 26,228.5 → 24,987 | 141,056 → 134,536 |
| typescript.js | 1.6144 → 1.8240 | 1.8535 → 1.9705 | 38,897 → 36,433.5 | 174,580 → 166,164 |

Scratch reduces RSS 4.6%/4.8% and faults 4.7%/6.3%, but raises instructions
8.6%/13.0% and cycles about 6.5%/6.3%. It is not ready to enable. Cycles vary
between the two runs; the instruction and fault effects repeat. With the option
off, instructions change +0.04%/+0.06%, faults stay flat, RSS changes -0.5%/-0.4%,
and cycles +1.3%/-2.0%. No default-path improvement is claimed.

2,984/7,121 functions (467,074/2,301,224 source bytes) are summarized, versus
2/4 matches in the literal-only spike. Main AST use falls 5.4/8.8 MiB, while
semantic retained capacity falls only 0.15/0.28 MiB despite eliminating
29,902/45,746 reference records. This supports examining reference reservation
and packed scope summaries next; it does not justify assuming all removed AST
bytes become RSS savings. Unit sizes stay 1,608,157/2,488,052 bytes. The release probe text segment grows
58,425,613 → 58,485,925 bytes (+0.10%); data/BSS remain below 560 KiB combined.

Reproduce the focused release comparison (quiet host, serial alternating modes):

```
scripts/agent-cargo.sh rustc --release --example tier0_prepare
python3 bench/tier0/preparse-measure.py --scratch-only \
  --parent PARENT_PROBE --candidate target/release/examples/tier0_prepare \
  --work target/mem-prep/session4/measure --cpu 10 --repetitions 3 \
  /data/ferro-agents/bench/youtube/base.js \
  /data/ferro-agents/bench/large/typescript.js
```

Perf measures preparation instructions, cycles and faults; wait4 measures
whole-process peak RSS/minor faults. Runtime seeding and diagnostic accounting
runs are separate. The parent/default/scratch modes separate option overhead
from the default parser changes. Keep the option off pending complete coverage
and acceptable cycles/faults/RSS evidence.

Integrator Test262 selections: `language/statements/function`,
`language/expressions/arrow-function`, `language/statements/class`,
`language/eval-code`. Run with `FERROSCRIPT_PREPARSE_SCRATCH=1`.
